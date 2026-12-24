#requires -Version 5.1
<#
Ace WSL: a tray app to see and control the Windows Subsystem for Linux.

  - Tray icon: green while WSL runs, grey while it is stopped.
  - Control panel: sliders for WSL's memory and CPU limits (written to %USERPROFILE%\.wslconfig).
  - Presets, Start WSL, Shut down WSL.
  - Game watch: when a listed game starts while WSL runs, asks whether to shut WSL down,
    lower its limit, or leave it; puts the limit back when the game closes.

A new limit applies the next time WSL starts: WSL reads .wslconfig only at start.
Settings: %LOCALAPPDATA%\AceWSL\config.json   Log: %LOCALAPPDATA%\AceWSL\acewsl.log
#>
param([switch]$SelfTest)

Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
[System.Windows.Forms.Application]::EnableVisualStyles()

$script:AppName   = 'Ace WSL'
$script:Version   = '0.1.0'
$script:ConfigDir = Join-Path $env:LOCALAPPDATA 'AceWSL'
$script:ConfigPath = Join-Path $script:ConfigDir 'config.json'
$script:LogPath   = Join-Path $script:ConfigDir 'acewsl.log'
$script:WslConfig = Join-Path $env:USERPROFILE '.wslconfig'
$script:WslExe    = Join-Path $env:WINDIR 'System32\wsl.exe'
$script:TotalGb   = [int][math]::Round((Get-CimInstance Win32_ComputerSystem).TotalPhysicalMemory / 1GB)
$script:Cpus      = [Environment]::ProcessorCount

function Write-Log([string]$Text) {
    try {
        if (-not (Test-Path $script:ConfigDir)) { New-Item -ItemType Directory -Force $script:ConfigDir | Out-Null }
        Add-Content -Path $script:LogPath -Value ("{0}  {1}" -f (Get-Date -Format 'yyyy-MM-dd HH:mm:ss'), $Text) -Encoding UTF8
    } catch { }
}

# ---------- settings ----------
function Get-DefaultSettings {
    [pscustomobject]@{
        promptOnGame  = $true
        gameProcesses = @('vodka', 'larp', 'game_scarlett_master')
        gamingMemoryGb = 8
        presets = @(
            [pscustomobject]@{ name = 'Gaming';   memoryGb = 8;  processors = [math]::Max(2, [int]($script:Cpus / 4)) }
            [pscustomobject]@{ name = 'Balanced'; memoryGb = [math]::Min(16, [math]::Max(4, [int]($script:TotalGb / 2))); processors = [math]::Max(2, [int]($script:Cpus / 2)) }
            [pscustomobject]@{ name = 'Build';    memoryGb = [math]::Max(4, [int]($script:TotalGb * 0.75)); processors = $script:Cpus }
        )
        # Programs that keep WSL alive (matched against their command line) are stopped before a
        # shutdown, or WSL comes straight back. afterRestore commands run when the game closes.
        hooks = [pscustomobject]@{ stopBeforeShutdown = @(); afterRestore = @() }
    }
}
function Get-Settings {
    $d = Get-DefaultSettings
    if (Test-Path $script:ConfigPath) {
        try {
            $s = Get-Content $script:ConfigPath -Raw | ConvertFrom-Json
            foreach ($p in $d.PSObject.Properties) { if ($null -eq $s.PSObject.Properties[$p.Name]) { $s | Add-Member -NotePropertyName $p.Name -NotePropertyValue $p.Value } }
            return $s
        } catch { Write-Log "config.json unreadable, using defaults: $($_.Exception.Message)" }
    }
    return $d
}
function Save-Settings($s) {
    if (-not (Test-Path $script:ConfigDir)) { New-Item -ItemType Directory -Force $script:ConfigDir | Out-Null }
    [IO.File]::WriteAllText($script:ConfigPath, ($s | ConvertTo-Json -Depth 6), (New-Object Text.UTF8Encoding $false))
}

# ---------- .wslconfig ----------
function Get-WslLimit {
    $mem = [math]::Max(1, [int]($script:TotalGb / 2)); $cpu = $script:Cpus   # WSL's own defaults
    if (Test-Path $script:WslConfig) {
        $section = ''
        foreach ($line in Get-Content $script:WslConfig) {
            if ($line -match '^\s*\[(.+?)\]') { $section = $Matches[1].ToLower(); continue }
            if ($section -ne 'wsl2') { continue }
            if ($line -match '^\s*memory\s*=\s*(\d+(?:\.\d+)?)\s*(GB|MB)?') {
                $mem = if ($Matches[2] -eq 'MB') { [int][math]::Round([double]$Matches[1] / 1024) } else { [int][math]::Round([double]$Matches[1]) }
            }
            if ($line -match '^\s*processors\s*=\s*(\d+)') { $cpu = [int]$Matches[1] }
        }
    }
    [pscustomobject]@{ MemoryGb = $mem; Processors = $cpu }
}
function Set-WslLimit([int]$MemoryGb, [int]$Processors) {
    $lines = New-Object System.Collections.Generic.List[string]
    if (Test-Path $script:WslConfig) { foreach ($l in Get-Content $script:WslConfig) { $lines.Add($l) } }
    $start = -1
    for ($i = 0; $i -lt $lines.Count; $i++) { if ($lines[$i] -match '^\s*\[wsl2\]\s*$') { $start = $i; break } }
    if ($start -lt 0) { $lines.Insert(0, '[wsl2]'); $lines.Insert(1, ''); $start = 0 }
    $end = $lines.Count
    for ($i = $start + 1; $i -lt $lines.Count; $i++) { if ($lines[$i] -match '^\s*\[') { $end = $i; break } }
    foreach ($pair in @(@('memory', "$($MemoryGb)GB"), @('processors', "$Processors"))) {
        $found = $false
        for ($i = $start + 1; $i -lt $end; $i++) {
            if ($lines[$i] -match "^\s*$($pair[0])\s*=") { $lines[$i] = "$($pair[0])=$($pair[1])"; $found = $true; break }
        }
        if (-not $found) { $lines.Insert($start + 1, "$($pair[0])=$($pair[1])"); $end++ }
    }
    [IO.File]::WriteAllLines($script:WslConfig, $lines, (New-Object Text.UTF8Encoding $false))
    Write-Log "limit set: memory=$($MemoryGb)GB processors=$Processors"
}

# ---------- WSL state ----------
function Get-WslState {
    $vm = Get-Process -Name 'vmmemWSL', 'vmmem' -ErrorAction SilentlyContinue | Select-Object -First 1
    [pscustomobject]@{ Running = [bool]$vm; UsedGb = if ($vm) { [math]::Round($vm.WorkingSet64 / 1GB, 1) } else { 0 } }
}
function Stop-KeepAlives($settings) {
    $patterns = @($settings.hooks.stopBeforeShutdown) | Where-Object { $_ }
    if (-not $patterns) { return }
    foreach ($p in Get-CimInstance Win32_Process) {
        if (-not $p.CommandLine -or $p.ProcessId -eq $PID) { continue }
        foreach ($pat in $patterns) {
            if ($p.CommandLine -like "*$pat*") {
                try { Stop-Process -Id $p.ProcessId -Force -ErrorAction Stop; Write-Log "stopped keep-alive pid $($p.ProcessId) ($pat)" } catch { Write-Log "could not stop pid $($p.ProcessId): $($_.Exception.Message)" }
                break
            }
        }
    }
}
function Invoke-AfterRestore($settings) {
    foreach ($cmd in @($settings.hooks.afterRestore) | Where-Object { $_ }) {
        try { Start-Process -FilePath 'cmd.exe' -ArgumentList '/c', $cmd -WindowStyle Hidden; Write-Log "ran afterRestore: $cmd" } catch { Write-Log "afterRestore failed: $($_.Exception.Message)" }
    }
}
function Stop-Wsl($settings) {
    Stop-KeepAlives $settings
    Start-Process -FilePath $script:WslExe -ArgumentList '--shutdown' -WindowStyle Hidden -Wait
    Write-Log 'wsl --shutdown'
}
function Start-Wsl {
    Start-Process -FilePath $script:WslExe -ArgumentList '-e', 'true' -WindowStyle Hidden
    Write-Log 'wsl started'
}

if ($SelfTest) {
    $l = Get-WslLimit; $s = Get-WslState
    "Ace WSL $script:Version self-test: RAM $script:TotalGb GB, $script:Cpus threads; limit $($l.MemoryGb) GB / $($l.Processors) CPUs; running=$($s.Running) used=$($s.UsedGb) GB"
    return
}

# ---------- single instance ----------
$created = $false
$script:Mutex = New-Object System.Threading.Mutex($true, 'Local\AceWSL.Tray', [ref]$created)
if (-not $created) { [System.Windows.Forms.MessageBox]::Show('Ace WSL is already running. Look for its icon in the taskbar tray.', $script:AppName) | Out-Null; return }

$script:Settings = Get-Settings
if (-not (Test-Path $script:ConfigPath)) { Save-Settings $script:Settings }
$script:GameRunning = $false
$script:Saved = $null      # the limit in force before a game lowered it or shut WSL down
Write-Log "started v$script:Version"

# ---------- icon ----------
function New-TrayIcon([bool]$Running) {
    $bmp = New-Object System.Drawing.Bitmap 32, 32
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.SmoothingMode = 'AntiAlias'; $g.TextRenderingHint = 'AntiAliasGridFit'
    $fill = if ($Running) { [System.Drawing.Color]::FromArgb(34, 160, 90) } else { [System.Drawing.Color]::FromArgb(110, 110, 118) }
    $brush = New-Object System.Drawing.SolidBrush $fill
    $g.FillEllipse($brush, 1, 1, 30, 30)
    $font = New-Object System.Drawing.Font('Segoe UI', 15, [System.Drawing.FontStyle]::Bold, [System.Drawing.GraphicsUnit]::Pixel)
    $fmt = New-Object System.Drawing.StringFormat; $fmt.Alignment = 'Center'; $fmt.LineAlignment = 'Center'
    $g.DrawString('A', $font, [System.Drawing.Brushes]::White, (New-Object System.Drawing.RectangleF 0, 0, 32, 33), $fmt)
    $g.Dispose(); $brush.Dispose(); $font.Dispose()
    [System.Drawing.Icon]::FromHandle($bmp.GetHicon())
}
$script:IconOn = New-TrayIcon $true
$script:IconOff = New-TrayIcon $false

$script:Tray = New-Object System.Windows.Forms.NotifyIcon
$script:Tray.Icon = $script:IconOff
$script:Tray.Text = $script:AppName
$script:Tray.Visible = $true

function Show-Tip([string]$Text) { $script:Tray.ShowBalloonTip(5000, $script:AppName, $Text, [System.Windows.Forms.ToolTipIcon]::Info) }

function Set-LimitAndOfferRestart([int]$MemoryGb, [int]$Processors) {
    Set-WslLimit $MemoryGb $Processors
    if ((Get-WslState).Running) {
        $r = [System.Windows.Forms.MessageBox]::Show("WSL is now limited to $MemoryGb GB and $Processors CPU threads, from its next start.`n`nRestart WSL now to apply it? Anything running inside WSL will be stopped.", $script:AppName, 'YesNo', 'Question')
        if ($r -eq 'Yes') { Stop-Wsl $script:Settings; Start-Wsl; Invoke-AfterRestore $script:Settings }
    } else { Show-Tip "WSL limit set to $MemoryGb GB and $Processors CPU threads." }
    Update-Status
}

# ---------- control panel ----------
function Show-ControlPanel {
    if ($script:Panel -and -not $script:Panel.IsDisposed) { $script:Panel.Activate(); return }
    $limit = Get-WslLimit
    $f = New-Object System.Windows.Forms.Form
    $f.Text = "$script:AppName"; $f.ClientSize = New-Object System.Drawing.Size 420, 300
    $f.FormBorderStyle = 'FixedDialog'; $f.MaximizeBox = $false; $f.StartPosition = 'CenterScreen'; $f.Icon = $script:IconOn
    $f.Font = New-Object System.Drawing.Font('Segoe UI', 9)

    $status = New-Object System.Windows.Forms.Label
    $status.SetBounds(16, 12, 388, 36); $f.Controls.Add($status)

    $memLabel = New-Object System.Windows.Forms.Label; $memLabel.SetBounds(16, 56, 388, 20); $f.Controls.Add($memLabel)
    $mem = New-Object System.Windows.Forms.TrackBar
    $mem.SetBounds(10, 76, 400, 45); $mem.Minimum = 2; $mem.Maximum = [math]::Max(4, $script:TotalGb - 4); $mem.TickFrequency = 2
    $mem.Value = [math]::Min($mem.Maximum, [math]::Max($mem.Minimum, $limit.MemoryGb)); $f.Controls.Add($mem)

    $cpuLabel = New-Object System.Windows.Forms.Label; $cpuLabel.SetBounds(16, 126, 388, 20); $f.Controls.Add($cpuLabel)
    $cpu = New-Object System.Windows.Forms.TrackBar
    $cpu.SetBounds(10, 146, 400, 45); $cpu.Minimum = 1; $cpu.Maximum = $script:Cpus; $cpu.TickFrequency = 1
    $cpu.Value = [math]::Min($cpu.Maximum, [math]::Max(1, $limit.Processors)); $f.Controls.Add($cpu)

    $note = New-Object System.Windows.Forms.Label
    $note.SetBounds(16, 196, 388, 34); $note.ForeColor = [System.Drawing.Color]::DimGray
    $note.Text = 'A new limit applies when WSL next starts. Leave some memory for Windows and whatever else you run.'
    $f.Controls.Add($note)

    $apply = New-Object System.Windows.Forms.Button; $apply.Text = 'Apply'; $apply.SetBounds(16, 250, 110, 32); $f.Controls.Add($apply)
    $stop = New-Object System.Windows.Forms.Button; $stop.Text = 'Shut down WSL'; $stop.SetBounds(136, 250, 130, 32); $f.Controls.Add($stop)
    $close = New-Object System.Windows.Forms.Button; $close.Text = 'Close'; $close.SetBounds(294, 250, 110, 32); $f.Controls.Add($close)

    $refresh = {
        $s = Get-WslState; $l = Get-WslLimit
        $status.Text = if ($s.Running) { "WSL is running, using $($s.UsedGb) GB.`nCurrent limit: $($l.MemoryGb) GB, $($l.Processors) CPU threads." } else { "WSL is stopped.`nCurrent limit: $($l.MemoryGb) GB, $($l.Processors) CPU threads." }
        $memLabel.Text = "Memory: $($mem.Value) GB of $script:TotalGb GB"
        $cpuLabel.Text = "CPU threads: $($cpu.Value) of $script:Cpus"
    }.GetNewClosure()
    $mem.Add_ValueChanged($refresh); $cpu.Add_ValueChanged($refresh)
    $apply.Add_Click({ Set-LimitAndOfferRestart $mem.Value $cpu.Value; & $refresh }.GetNewClosure())
    $stop.Add_Click({ Stop-Wsl $script:Settings; Update-Status; & $refresh }.GetNewClosure())
    $close.Add_Click({ $f.Close() }.GetNewClosure())
    $t = New-Object System.Windows.Forms.Timer; $t.Interval = 3000; $t.Add_Tick($refresh); $t.Start()
    $f.Add_FormClosed({ $t.Stop(); $t.Dispose() }.GetNewClosure())
    & $refresh
    $script:Panel = $f
    $f.Show(); $f.Activate()
}

# ---------- game prompt ----------
function Show-GamePrompt([string]$Game, $State, $Limit) {
    $f = New-Object System.Windows.Forms.Form
    $f.Text = $script:AppName; $f.ClientSize = New-Object System.Drawing.Size 470, 150
    $f.FormBorderStyle = 'FixedDialog'; $f.MaximizeBox = $false; $f.MinimizeBox = $false
    $f.StartPosition = 'CenterScreen'; $f.TopMost = $true; $f.Icon = $script:IconOn
    $f.Font = New-Object System.Drawing.Font('Segoe UI', 9)
    $msg = New-Object System.Windows.Forms.Label; $msg.SetBounds(16, 14, 440, 70)
    $low = [int]$script:Settings.gamingMemoryGb
    $msg.Text = "$Game has started and WSL is running (using $($State.UsedGb) GB, limit $($Limit.MemoryGb) GB).`n`nShutting down or lowering stops anything running inside WSL. The limit is put back when the game closes."
    $f.Controls.Add($msg)
    $b1 = New-Object System.Windows.Forms.Button; $b1.Text = 'Shut down WSL'; $b1.SetBounds(16, 100, 140, 34); $b1.DialogResult = 'Yes'
    $b2 = New-Object System.Windows.Forms.Button; $b2.Text = "Lower to $low GB"; $b2.SetBounds(164, 100, 140, 34); $b2.DialogResult = 'No'
    $b3 = New-Object System.Windows.Forms.Button; $b3.Text = 'Leave it'; $b3.SetBounds(312, 100, 140, 34); $b3.DialogResult = 'Cancel'
    $f.Controls.AddRange(@($b1, $b2, $b3)); $f.AcceptButton = $b3; $f.CancelButton = $b3
    $r = $f.ShowDialog(); $f.Dispose()
    switch ($r) { 'Yes' { 'shutdown' } 'No' { 'lower' } default { 'leave' } }
}

function Test-Game {
    $names = @($script:Settings.gameProcesses) | Where-Object { $_ }
    if (-not $names) { return $null }
    $p = Get-Process -Name $names -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($p) { $p.ProcessName } else { $null }
}

function Update-Status {
    $s = Get-WslState; $l = Get-WslLimit
    $script:Tray.Icon = if ($s.Running) { $script:IconOn } else { $script:IconOff }
    $text = if ($s.Running) { "Ace WSL: running, $($s.UsedGb) of $($l.MemoryGb) GB" } else { "Ace WSL: stopped (limit $($l.MemoryGb) GB)" }
    $script:Tray.Text = $text.Substring(0, [math]::Min(63, $text.Length))
    $script:StatusItem.Text = if ($s.Running) { "WSL running: $($s.UsedGb) GB used, limit $($l.MemoryGb) GB / $($l.Processors) CPUs" } else { "WSL stopped: limit $($l.MemoryGb) GB / $($l.Processors) CPUs" }
    $script:StartItem.Enabled = -not $s.Running
    $script:StopItem.Enabled = $s.Running
}

function Invoke-GameWatch {
    $game = Test-Game
    if ($game -and -not $script:GameRunning) {
        $script:GameRunning = $true
        $s = Get-WslState
        if ($script:Settings.promptOnGame -and $s.Running) {
            $l = Get-WslLimit
            $choice = Show-GamePrompt $game $s $l
            Write-Log "game $game started, choice: $choice"
            if ($choice -eq 'shutdown') { $script:Saved = $l; Stop-Wsl $script:Settings }
            elseif ($choice -eq 'lower') {
                $script:Saved = $l
                Set-WslLimit ([int]$script:Settings.gamingMemoryGb) $l.Processors
                Stop-Wsl $script:Settings; Start-Wsl; Invoke-AfterRestore $script:Settings
            }
        }
    } elseif (-not $game -and $script:GameRunning) {
        $script:GameRunning = $false
        if ($script:Saved) {
            Set-WslLimit $script:Saved.MemoryGb $script:Saved.Processors
            $running = (Get-WslState).Running
            Invoke-AfterRestore $script:Settings
            Show-Tip ("Game closed. WSL limit is back to $($script:Saved.MemoryGb) GB" + $(if ($running) { '; restart WSL to apply it.' } else { '.' }))
            Write-Log 'game closed, limit restored'
            $script:Saved = $null
        }
    }
}

# ---------- menu ----------
$menu = New-Object System.Windows.Forms.ContextMenuStrip
$script:StatusItem = New-Object System.Windows.Forms.ToolStripMenuItem 'WSL'
$script:StatusItem.Enabled = $false
[void]$menu.Items.Add($script:StatusItem)
[void]$menu.Items.Add((New-Object System.Windows.Forms.ToolStripSeparator))
$open = New-Object System.Windows.Forms.ToolStripMenuItem 'Control panel...'
$open.Add_Click({ Show-ControlPanel }); [void]$menu.Items.Add($open)
$presetMenu = New-Object System.Windows.Forms.ToolStripMenuItem 'Presets'
foreach ($p in @($script:Settings.presets)) {
    $item = New-Object System.Windows.Forms.ToolStripMenuItem ("{0} ({1} GB, {2} CPUs)" -f $p.name, $p.memoryGb, $p.processors)
    $item.Tag = $p
    $item.Add_Click({ param($sender, $e) Set-LimitAndOfferRestart ([int]$sender.Tag.memoryGb) ([int]$sender.Tag.processors) })
    [void]$presetMenu.DropDownItems.Add($item)
}
[void]$menu.Items.Add($presetMenu)
[void]$menu.Items.Add((New-Object System.Windows.Forms.ToolStripSeparator))
$script:StartItem = New-Object System.Windows.Forms.ToolStripMenuItem 'Start WSL'
$script:StartItem.Add_Click({ Start-Wsl; Invoke-AfterRestore $script:Settings; Start-Sleep -Milliseconds 800; Update-Status })
[void]$menu.Items.Add($script:StartItem)
$script:StopItem = New-Object System.Windows.Forms.ToolStripMenuItem 'Shut down WSL'
$script:StopItem.Add_Click({ Stop-Wsl $script:Settings; Update-Status })
[void]$menu.Items.Add($script:StopItem)
[void]$menu.Items.Add((New-Object System.Windows.Forms.ToolStripSeparator))
$ask = New-Object System.Windows.Forms.ToolStripMenuItem 'Ask me when a game starts'
$ask.CheckOnClick = $true; $ask.Checked = [bool]$script:Settings.promptOnGame
$ask.Add_Click({ param($sender, $e) $script:Settings.promptOnGame = $sender.Checked; Save-Settings $script:Settings })
[void]$menu.Items.Add($ask)
$cfg = New-Object System.Windows.Forms.ToolStripMenuItem 'Open settings file'
$cfg.Add_Click({ Start-Process notepad.exe $script:ConfigPath }); [void]$menu.Items.Add($cfg)
[void]$menu.Items.Add((New-Object System.Windows.Forms.ToolStripSeparator))
$exit = New-Object System.Windows.Forms.ToolStripMenuItem 'Exit'
$exit.Add_Click({ $script:Tray.Visible = $false; [System.Windows.Forms.Application]::Exit() })
[void]$menu.Items.Add($exit)
$script:Tray.ContextMenuStrip = $menu
$script:Tray.Add_MouseClick({ param($sender, $e) if ($e.Button -eq 'Left') { Show-ControlPanel } })

$script:Timer = New-Object System.Windows.Forms.Timer
$script:Timer.Interval = 4000
$script:Timer.Add_Tick({
    $script:Timer.Stop()
    try { Update-Status; Invoke-GameWatch } catch { Write-Log "tick error: $($_.Exception.Message) at $($_.InvocationInfo.ScriptLineNumber)" }
    finally { $script:Timer.Start() }
})
try { $script:GameRunning = [bool](Test-Game); Update-Status } catch { Write-Log "startup error: $($_.Exception.Message)" }
$script:Timer.Start()
[System.Windows.Forms.Application]::Run()
$script:Tray.Visible = $false; $script:Tray.Dispose()
Write-Log 'exited'
