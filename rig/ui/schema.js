// Documented .wslconfig keys (Microsoft Learn, "Advanced settings configuration in WSL").
// type: bool | text | size | number | select. `def` is WSL's default, shown when the key is absent.
const WSLCONFIG = [
  { group: 'Resources', items: [
    { s: 'wsl2', k: 'memory', type: 'size', def: '50% of RAM', label: 'Memory limit', help: 'Most memory the WSL virtual machine may use, for example 8GB.' },
    { s: 'wsl2', k: 'processors', type: 'number', def: 'all', label: 'Processors', help: 'How many logical processors WSL may use.' },
    { s: 'wsl2', k: 'swap', type: 'size', def: '25% of RAM', label: 'Swap size', help: 'Swap space for the virtual machine. 0 turns swap off.' },
    { s: 'wsl2', k: 'swapFile', type: 'text', def: '%Temp%\\swap.vhdx', label: 'Swap file', help: 'Windows path of the swap disk.' },
    { s: 'wsl2', k: 'defaultVhdSize', type: 'size', def: '1TB', label: 'Default disk size', help: 'Maximum size for the disk of newly created distros.' },
    { s: 'experimental', k: 'autoMemoryReclaim', type: 'select', options: ['dropCache', 'gradual', 'disabled'], def: 'dropCache', label: 'Give memory back', help: 'How WSL returns unused memory to Windows when idle.' },
    { s: 'experimental', k: 'sparseVhd', type: 'bool', def: 'false', label: 'Sparse disks', help: 'New distro disks shrink automatically as space is freed.' },
  ] },
  { group: 'Networking', items: [
    { s: 'wsl2', k: 'networkingMode', type: 'select', options: ['nat', 'mirrored', 'none'], def: 'nat', label: 'Networking mode', help: 'Mirrored shares the PC\'s network interfaces with WSL; NAT gives WSL its own address.' },
    { s: 'wsl2', k: 'localhostForwarding', type: 'bool', def: 'true', label: 'Localhost forwarding', help: 'Ports opened in WSL are reachable from Windows at localhost (NAT mode).' },
    { s: 'wsl2', k: 'firewall', type: 'bool', def: 'true', label: 'Windows firewall applies', help: 'Windows Firewall and Hyper-V firewall rules filter WSL traffic.' },
    { s: 'wsl2', k: 'dnsTunneling', type: 'bool', def: 'true', label: 'DNS tunnelling', help: 'DNS requests from WSL go through Windows, which helps with VPNs.' },
    { s: 'wsl2', k: 'dnsProxy', type: 'bool', def: 'true', label: 'DNS proxy', help: 'In NAT mode, point Linux at the NAT address for DNS.' },
    { s: 'wsl2', k: 'autoProxy', type: 'bool', def: 'true', label: 'Use Windows proxy', help: 'WSL picks up the HTTP proxy configured in Windows.' },
    { s: 'experimental', k: 'hostAddressLoopback', type: 'bool', def: 'false', label: 'Host address loopback', help: 'Mirrored mode only: reach the PC from WSL by the PC\'s own address.' },
    { s: 'experimental', k: 'ignoredPorts', type: 'text', def: '', label: 'Ignored ports', help: 'Mirrored mode only: comma-separated ports Linux may bind even if Windows uses them.' },
  ] },
  { group: 'Behaviour', items: [
    { s: 'wsl2', k: 'vmIdleTimeout', type: 'number', def: '60000', label: 'VM idle timeout (ms)', help: 'How long the virtual machine stays up after the last distro stops.' },
    { s: 'general', k: 'instanceIdleTimeout', type: 'number', def: '15000', label: 'Distro idle timeout (ms)', help: 'How long an idle distro keeps running. -1 keeps it running.' },
    { s: 'wsl2', k: 'guiApplications', type: 'bool', def: 'true', label: 'Linux GUI apps', help: 'WSLg support for graphical Linux apps.' },
    { s: 'wsl2', k: 'nestedVirtualization', type: 'bool', def: 'true', label: 'Nested virtualisation', help: 'Lets you run virtual machines inside WSL.' },
    { s: 'wsl2', k: 'gpuSupport', type: 'bool', def: 'true', label: 'GPU access', help: 'Linux apps may use the PC\'s graphics card.' },
    { s: 'wsl2', k: 'safeMode', type: 'bool', def: 'false', label: 'Safe mode', help: 'Start WSL with many features off, to recover a broken setup.' },
    { s: 'wsl2', k: 'debugConsole', type: 'bool', def: 'false', label: 'Debug console', help: 'Show a console with kernel messages when WSL starts.' },
  ] },
  { group: 'Kernel', items: [
    { s: 'wsl2', k: 'kernel', type: 'text', def: 'built in', label: 'Custom kernel', help: 'Windows path of a custom Linux kernel.' },
    { s: 'wsl2', k: 'kernelModules', type: 'text', def: '', label: 'Kernel modules disk', help: 'Windows path of a custom modules VHD.' },
    { s: 'wsl2', k: 'kernelCommandLine', type: 'text', def: '', label: 'Kernel command line', help: 'Extra kernel arguments.' },
  ] },
];
