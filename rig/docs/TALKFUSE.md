# Signing in with Talk Fuse, and sharing themes and setups

State: a design. **Nothing here is built**, in Ace Rig or on Talk Fuse. It was written on 29 December 2026 against what the Talk Fuse single sign-on session reported that day (TalkFuse.com `main` at `d26dbe994`, plugin `talkfuse-sso`, pushed but neither deployed nor activated on the live site). Where this document says what Talk Fuse does, that is the session's report and its README (`assets/plugins/talkfuse-sso/README.md` in the TalkFuse.com checkout). I have not read that code myself. If the plugin changes, it wins and this document is to be brought in line.

The aim: a person may sign in to Ace Rig with a Talk Fuse account, keep their setup there so a second PC can take it, and give and take themes through Talk Fuse as a market. Ace Rig works exactly as today without any of it. Nobody ever has to sign in.

## The short of it

- Sign-in is OAuth 2.1 authorisation code with PKCE, in the person's own browser, coming back to a listener on `127.0.0.1`. Ace Rig never shows a password box and never sees a password.
- The refresh token goes into Windows Credential Manager. Nothing of the sign-in is written to `settings.json`.
- What travels is looks and choices. Paths, commands, host names, towns, screen ids and every consent stay on the PC, for a private sync as much as for a published theme.
- Nothing that is run ever arrives from Talk Fuse: no pins, no dashboard keys, no hooks.
- Talk Fuse has to add four things before any of it works: go live, an `ace-rig` client with a loopback return address, a place to keep a setup, and the market itself. Only the first of these exists as code.
- One piece needs nothing from Talk Fuse and is worth having anyway: a whole setup as a file. It comes first.

## What Talk Fuse has today

| | |
|---|---|
| Flow | OAuth 2.1 authorisation code, PKCE with S256 required, `state` required (16 to 256 URL-safe characters). No device code, no implicit flow, not OpenID Connect: there is no ID token |
| Base | `https://talkfuse.com/wp-json/talkfuse-sso/v1` |
| `GET /authorize` | `response_type=code`, `client_id`, `redirect_uri`, `scope`, `state`, `code_challenge`, `code_challenge_method=S256`. The person signs in on Talk Fuse's own page (password, Google, Discord, passkeys) and sees an approval screen the first time. `prompt=consent` shows it again |
| `POST /token` | form or JSON, no cookies. `grant_type=authorization_code` with `client_id`, `redirect_uri`, `code`, `code_verifier`; or `grant_type=refresh_token` with `client_id`, `refresh_token` |
| `GET /userinfo` | with `Authorization: Bearer`. Gives `sub`, `username`, `name`, `picture`, `profile`, `client_id`, `scope`, `exp`, `iss` |
| `POST /revoke` | `token`, `client_id`. Ends the whole sign-in. Always answers 200 |
| `GET /metadata` | a document in the manner of RFC 8414. There is no `/.well-known` address and no JWKS |
| `GET /apps` | a page where the member ends app sign-ins |
| Tokens | all opaque random strings, kept on the server as SHA-256 hashes. Code: 2 minutes, used once. Access: 1 hour. Refresh: a new one on every use, and showing a used one again ends the whole sign-in. A sign-in lasts 14 days from when it began, however often it is refreshed. A changed password or a removed account ends every sign-in |
| Scopes | `profile` (id, username, display name, picture, profile address, never the email address), open to every confirmed member. `fuse-quest:build` is reserved and closed |
| Clients | a fixed list in the plugin, with a server-side filter `talkfuse_sso_clients`. Today `fuse-forge` and `ace-editor`, both public clients with no secret and exactly one https return address, compared character for character |
| For other Talk Fuse code | `TalkFuse_SSO::verify( $token )` gives the user id, client id, scopes and expiry. A token never becomes a logged-in WordPress user |

What does not exist: an Ace Rig client, any return address a desktop app could use, any scope or address for themes or setups, and the live deployment itself. The pop-up flow has not been run end to end in a real browser yet. The 14 days, the absence of an email scope and the remembered approval are that session's defaults and may change.

## Signing in

### The flow

1. The person presses **Sign in with TalkFuse** on a new Account page in the main window. That is the only button: Google and Discord are choices on Talk Fuse's own page.
2. The core makes a `code_verifier` (32 bytes from `getrandom`, base64url), its S256 challenge and a `state`, and starts listening on `127.0.0.1` at a port Windows picks.
3. It opens the default browser at `/authorize` with `client_id=ace-rig`, `redirect_uri=http://127.0.0.1:<port>/signin` and `scope=profile` plus whatever the person is signing in for (see Scopes).
4. The person signs in and approves in the browser. Talk Fuse sends the browser to the listener with `code` and `state`.
5. The listener takes one request. The path has to be `/signin` and the `state` has to be the one sent, or it answers 400 and goes on waiting. It answers with a small page of its own that says the tab can be closed, and stops listening.
6. The core exchanges the code at `/token`, asks `/userinfo` who that is, stores the refresh token and brings the main window forward.

The listener gives up after five minutes, or when the person presses Cancel. Only one sign-in is in flight at a time.

### Why the system browser and loopback

- **Never the webview.** A password typed into a window Ace Rig draws is a password Ace Rig could read, and passkeys and the person's saved sign-ins live in their browser. RFC 8252 says the same.
- **Loopback over a custom scheme.** `acerig://signin` would need a scheme written to the registry by the installer, a second copy of Ace Rig started by the browser and handed over through `tauri-plugin-single-instance`, and a looser `form-action` in the Content-Security-Policy of Talk Fuse's approval page, which today blocks a redirect to anything that is not https in Chromium. Loopback needs none of that in Ace Rig, and Ace Rig already has a listener of this shape in `debug_link.rs`.
- **`127.0.0.1`, not `localhost`**, which a hosts file may point elsewhere.

Loopback does need one change on Talk Fuse: the return address is compared character for character, so a port that Windows picks fails. RFC 8252 section 7.3 asks a server to ignore the port for loopback addresses, and that is the change to ask for. A fixed port would work with no more than a list entry, but another program may hold it, and then sign-in fails for a reason nobody can see.

### The exchange happens in Rust

All calls to Talk Fuse come from the core, through the `reqwest` that the weather and the updater already use: https only, no redirects followed, a timeout, and `AceRig/<version> https://rig.acemedia.ninja` as the user agent. The token address checks the `Origin` header against the client's registered origins when one is sent, so a call from the page would be refused, and a token would be in reach of whatever a page shows. The page asks the core "who is signed in" and gets a name and a picture address back. It never holds a token.

The host is a constant in the code. `/metadata` may be read to check that the addresses still match, but an address on another host is never followed.

### Scopes

`profile` alone is enough to show who is signed in. Two new ones are proposed, both to be opened on Talk Fuse:

| Scope | Lets Ace Rig | Asked for |
|---|---|---|
| `rig:sync` | read and write the member's own private setup | when sync is first turned on |
| `rig:publish` | publish, change and withdraw the member's own themes | when the person first publishes |

Looking through the market and taking a theme needs no sign-in at all.

### Where the tokens are kept

- **The refresh token** is a generic credential in Windows Credential Manager, target `AceRig:TalkFuse`, through `CredWriteW`, `CredReadW` and `CredDeleteW` (`windows-sys`, feature `Win32_Security_Credentials`). Windows keeps it encrypted for the Windows user. Opaque tokens are well under the 2560 bytes a credential may hold.
- **The access token** lives in memory only, for its hour.
- **Nothing** of either goes into `settings.json`, the log, the debug link's answers or an error shown on a page. `settings.json` is a file people post when they ask for help.
- `settings.json` gains one small entry, `account`, with only what is safe to read aloud: whether sync is on, and the revision last seen. The name and picture are asked for afresh and kept in memory.

### Refreshing

Refresh tokens rotate, and a used one shown twice ends the sign-in. So:

- One refresh at a time, behind a lock. Everything that needs a token waits for it.
- The new refresh token is written to Credential Manager before the new access token is used.
- Only the running app refreshes. `ace-rig.exe --mcp` and the installer never touch the credential.
- A refresh is made when a token is needed and the old one has under a minute left. Nothing refreshes on a timer: an Ace Rig that nobody asks anything of stays silent on the network.
- A network error leaves the sign-in as it is. Only an answer from Talk Fuse that the grant is no longer good (`invalid_grant`) signs the person out here.

If Ace Rig is killed between receiving a new refresh token and storing it, that sign-in is lost and the person signs in again. That is rare and harmless.

**The 14 days.** As built, a sign-in ends a fortnight after it began. For a web page that is fine. For a desktop app it means the browser opens every two weeks, and a PC left alone for a holiday has stopped syncing when the person is back. Either the limit becomes longer or sliding for the `ace-rig` client, or Ace Rig says plainly "Signed out after 14 days, sign in again" and nothing else breaks. This is the owner's call, listed at the end.

## What a theme and a setup are

Ace Rig already has two shared formats, both "data and nothing else", both cleaned value by value on the way in:

- `ace-rig-dock` (`dock/model.rs`, `Dock::export` and `Dock::import`): the strips of a dock, with `only_looks` taking out pictures, paths and towns in both directions.
- `ace-rig-look` (`style.rs`): how windows look.

A **theme** is how the PC looks. A **setup** is a theme plus how Ace Rig behaves. Both are one new format, `ace-rig-setup`, version 1: a JSON file of named parts, each optional, each read by the code that already owns it. A part that this version does not know is kept out, and the rest still applies.

| Part | From | In a theme | In a private setup |
|---|---|---|---|
| `dock` | `Dock::export`: strips, groups, pieces and skins | yes | yes |
| `windows` | the `ace-rig-look` of `style.rs`, with the named mixes | yes | yes |
| `app` | `theme`, `accent`, `corners`, `backdrop`, `tray_icon`, `tray_tint`, `glitch`, `click_sounds` | yes | yes |
| `wallpaper` | `kind`, `scene`, `rotate_mins` and the scene names of a playlist. Only Ace Rig's own scenes | yes | yes |
| `taskbar` | `size_side`, `size_flat`, `align`, `look`, `hide` and its timings | yes | yes |
| `dashboard` | the pages and their tiles: kind, place, size, and options that are short words, numbers and switches | yes | yes |
| `colours` | the colours kept for the picker (`colours.json`) | yes | yes |
| `behaviour` | `modes`, `notifications`, `sample_ms`, `hover_open`, `match_taskbar`, `close_to_tray`, `confirm_shutdown`, the pause switches of the wallpaper | no | yes |
| `wsl` | `presets`, `rules`, `game_watch` | no | to be decided, see the questions |

### What never leaves the PC

Neither published nor privately synced, in version 1:

| What | Where it is | Why |
|---|---|---|
| Pinned apps | `dock.pins` | paths and arguments: they say what is installed, and they are commands |
| Keys of the person's own | `deck` | programs, files, links and shortcuts to press. Commands |
| Other computers | `remote.hosts` | SSH host names |
| Pictures and videos | `Skin::picture`, `Pin::icon`, `wallpaper.video`, video entries in `wallpaper.playlist` | full paths, with the Windows user name in them, to files the other PC does not have |
| Folder stacks | the `path` of a `folder` piece | a path |
| Weather towns | `town`, `country`, `region`, `lat`, `lon` of a `weather` piece or tile | where the person lives |
| Screens | `wallpaper.screens`, `dashboard.screen` | ids of this PC's monitors |
| Consents and "on" switches for what changes Windows | `dock.on`, `dock.kept`, `dock.weather`, `taskbar.hook`, `taskbar.allowed`, `dashboard.on`, `debug_link`, `run_hooks`, whether the window look is on | a second PC has not agreed to anything. A setup that arrives may fill the dock in. It may not switch it on |
| State and journals | `taskbar.trip`, `edge_before`, `tucked`, `rules_imported`, `mode.json`, `dock-room.json`, `windows-colours.json`, `tweaks.json`, `tools.json`, `gpu-trial.json`, `weather.json` | notes about this PC, some of them what undo puts back |
| Hooks from Ace WSL | `%LOCALAPPDATA%\AceWSL\config.json` | commands |
| The sign-in | Credential Manager | |

Two rules sit under that table, and new settings are to be judged by them:

1. **Nothing that is run arrives from Talk Fuse.** If an account is taken over, the worst a setup from the server can do is make a PC ugly. This is why pins and dashboard keys stay out even of a private sync, where the convenience would be real. It can be looked at again later, with the commands shown for approval one by one on the PC that receives them.
2. **A choice travels, a consent does not.** Everything that asks "are you sure" on one PC asks again on the next.

The filter runs on the way out and again on the way in, as `only_looks` does, because whoever wrote the file or holds the account may not have left things out. Unknown text values that hold `\`, `/` or `:` are dropped on principle, as the dock already does.

### Taking one in

A setup from Talk Fuse is treated like a file from a stranger:

- at most 256 KB, as a dock layout today, and it has to say `"format": "ace-rig-setup"`;
- one from a later version is refused with a plain sentence;
- every part goes through its owner's `clean` or `Look::set`;
- before anything changes, the person sees what the setup holds, part by part, and may leave parts out;
- what was there before is kept as "Before <name>" and one press puts it back.

## The market

### In Ace Rig

A Themes page in the main window, drawn by Ace Rig from JSON that the core fetched. It is not a web page inside the app: the main window may press every key Ace Rig has, so it shows nothing from elsewhere.

- **Browse**, without signing in: name, author's Talk Fuse name, a description, what parts it holds, which version of Ace Rig it needs.
- **The preview is drawn from the data**, by Ace Rig, with the code that draws the dock preview today. Not a screenshot: a screenshot of somebody's desktop shows their files, their windows and their wallpaper, and would have to be moderated as a picture.
- **Take**: fetch, show, apply, as above.
- **Publish**, signed in with `rig:publish`: pick the parts, give it a name and a description, see the exact JSON that will be sent, confirm. What the filter took out is listed, so nobody wonders where their wallpaper video went.
- **Mine**: change or withdraw what one has published.

Themes in version 1 are free and hold no pictures. Both are questions for the owner. Pictures would need uploads, storage, size limits and moderation of images on Talk Fuse, and are a later piece.

### What Talk Fuse needs to add

In order. None of the last three is designed on the Talk Fuse side; the shapes below are a proposal for that session to change as suits the site.

1. **Go live.** Deploy and activate `talkfuse-sso`. Waits on the owner.
2. **An `ace-rig` client.** One entry in the list: public, no secret, return address `http://127.0.0.1/signin`, with the port ignored for `http://127.0.0.1` addresses (RFC 8252 section 7.3). No browser origin, since Ace Rig never calls from a page.
3. **Scopes** `rig:sync` and `rig:publish`, opened for confirmed members through the existing filter.
4. **A longer or sliding sign-in for `ace-rig`**, if the owner wants one.
5. **A place for one private setup per member**, at for example `/wp-json/talkfuse-rig/v1`:
   - `GET /setup` gives the setup and a revision; `PUT /setup` with `If-Match: <revision>` replaces it, and answers 412 if another PC got there first; `DELETE /setup` removes it.
   - Checked with `TalkFuse_SSO::verify`, needing `rig:sync` and `client_id` `ace-rig`. Kept against the user id.
   - At most 256 KB, valid JSON with the right `format`. The server does not need to understand the rest.
   - Deleted with the account.
6. **The market**:
   - `GET /themes` (a page of results, with search and order), `GET /themes/<id>`: public, cacheable, no sign-in.
   - `POST /themes`, `PUT /themes/<id>`, `DELETE /themes/<id>`: `rig:publish`, own themes only.
   - `POST /themes/<id>/report`.
   - The same size and format checks, a limit on how many a member may publish in a day, names and descriptions as plain text.
   - Pages on talkfuse.com to look through themes in a browser, and a way for a moderator to take one down. Whether a theme shows before or after somebody has looked at it is for the owner.
   - Counts of how often a theme was taken, if wanted, counted on the server from the fetch. Ace Rig sends nothing about the PC with it.

The market is the large piece, and it is a Talk Fuse feature far more than an Ace Rig one.

## Sync

One private setup per account, whole, with a revision number. Not a merge of single settings: the parts are small, and merging two docks field by field makes a dock nobody designed.

- **By hand first.** Two keys on the Account page: "Send this PC's setup" and "Fetch my setup". Ace Rig's rule so far is that nothing goes onto the network by itself (the updater checks when asked, the weather only after a yes), and sync starts the same way.
- Before a send, the page shows what will go. Before a fetch is applied, it shows what will change, as for a theme, and keeps the old one for undo.
- If the server's revision is not the one this PC last saw, Ace Rig says that another PC has sent a setup since, and asks which to keep. It never picks by itself.
- **"Keep in step" later**, as a switch that is off: fetch at start and send a little after a change. It needs the conflict question to be good first.
- The server is told nothing about the PC: no machine name, no Windows version, no list of screens. A setup may carry a label the person typed ("Desk", "Laptop"), and nothing else says where it came from.

## Signing out, and being offline

**Signing out** calls `/revoke`, deletes the credential, forgets the access token and the name, and turns sync off. If Talk Fuse cannot be reached, the credential is deleted all the same and the page says that the sign-in may still be listed at talkfuse.com under the member's apps. Everything on the PC stays as it is: signing out never takes a setting away. The private setup on Talk Fuse stays too, until the person deletes it with a key of its own.

**Signed out by Talk Fuse** (a changed password, an ended sign-in on the apps page, the 14 days): the next call is refused, Ace Rig deletes the credential and says so once, on the Account page and nowhere else. No pop-up over a game.

**Offline**, or Talk Fuse down: Ace Rig is as it is today. The Account page says it could not reach Talk Fuse. A send or fetch fails with a plain sentence and can be pressed again. Themes already taken are ordinary settings and need nothing. Nothing waits on the network at start-up, and no page of the main window is empty because a server is slow.

**Uninstalling** is to remove the credential as well. I have not checked what the uninstaller clears today.

## The pieces, in order

Sizes are rough: small is a day or two, medium about a week, large several weeks.

| # | Piece | Where | Size | Needs |
|---|---|---|---|---|
| 1 | The `ace-rig-setup` format: export and import of a whole theme or setup as a file, the filter, the preview and undo | Ace Rig | medium | nothing. Useful with no account at all, and everything after it stands on it |
| 2 | Deploy and activate single sign-on | Talk Fuse | owner's yes | |
| 3 | `ace-rig` client with the loopback rule | Talk Fuse | small | 2 |
| 4 | Sign-in: PKCE, the listener, the exchange, Credential Manager, refresh, the Account page, sign-out | Ace Rig | medium | 3 to try for real. Can be written against a stand-in server before |
| 5 | `rig:sync` and the private setup store | Talk Fuse | small to medium | 2 |
| 6 | Sync by hand, with the conflict question | Ace Rig | medium | 1, 4, 5 |
| 7 | The market: addresses, pages, moderation | Talk Fuse | large | 2, and the owner's answers below |
| 8 | Themes page: browse and take | Ace Rig | medium | 1, 7 |
| 9 | Publish and "Mine" | Ace Rig | small to medium | 4, 8 |
| 10 | "Keep in step" | Ace Rig | small | 6 |
| 11 | Pictures in themes | both | large | 7, and a decision on storage |

New code in Ace Rig would be a module `talkfuse` (the flow, the tokens, the calls) and a module `setup` (the format), with their pages in `ui/`. New dependencies: the `Win32_Security_Credentials` feature of `windows-sys`, and SHA-256 for the PKCE challenge (`ring` is already built for `rustls`, so it costs a line in `Cargo.toml`, not a new crate in the binary). No Tauri plugin is needed.

## What the sign-on session said about an `ace-rig` client

Asked later the same day, as a question only. Nothing was changed on Talk Fuse.

- **Size.** Small: 40 to 60 lines in `includes/class-talkfuse-sso.php`, and about ten test checks.
- **What changes there.** The list entry. The return-address comparison, which ignores the port only where the registered address is http on the literal `127.0.0.1`, with scheme, host and path still exact. The approval page's `form-action`, which blocks the hop to `http://127.0.0.1:<port>` on the first approval in Chromium and so needs `http://127.0.0.1:*` for a loopback client: the loopback way does need this one change to the page after all. The page's wording, which would otherwise say "back to 127.0.0.1". And loopback addresses are to be kept out of the list of browser origins, so no local web page counts as the app.
- **No change** to the Origin check on `/token`: a call from Rust sends no Origin and passes.
- **Always ask.** For the web clients a second sign-in goes straight through, which is safe because the code can only go back to their https address. For a loopback client any program on the PC could open the same request with its own port, and would get a token without a question once Ace Rig has been approved. The session proposes a flag so that a native client shows the approval screen every time. I agree, and it is question 10 below.
- **What `/token` answers.** 400 `invalid_grant` for a refresh token that is spent, out of date, ended or not this client's, all alike on purpose. 401 `invalid_client`. 429 `slow_down` over 60 token requests in 5 minutes from one address. 503 `temporarily_unavailable` while the off switch is on. So `invalid_grant` and `invalid_client` mean signed out, and 429, 503, any other 5xx, an answer that is not JSON or no answer mean trouble: keep the token and try later. `/userinfo` answers 401 `invalid_token` for an access token that has ended.
- **A lost answer.** If the answer to a refresh is lost on the way after the server has rotated, the next try with the old token counts as a replay and ends the sign-in. Rare, and the person signs in again.
- **Lifetime.** A longer or sliding one for a single client is about ten lines. The session suggests sliding with a ceiling, for example 30 days unused and 180 days in all.

## The `ace-rig` client as built

The sign-on session reported on 30 December 2026 that the owner asked it for this client, and that it is built and committed (TalkFuse.com `b4d70bfea`), **not yet pushed and not live**. This is its report. The reference is the section "For a desktop app (Ace Rig)" in the plugin's README. It answers questions 1 and 10 below, and leaves question 2 as it was.

- **Client.** `client_id` `ace-rig`, public, PKCE with S256, scope `profile` only.
- **Return address.** `http://127.0.0.1:<port>/signin`, with any port from 1 to 65535. Only the port is free. Refused: `localhost`, https, any other path (also `/signin/`), a query or fragment, a user part, `[::1]`, other 127.x addresses, port 0 and a port with a leading zero. The exchange at `/token` has to repeat the exact address, port included.
- **Always asked.** The approval screen shows at every sign-in and approval is never remembered for this client, whatever `prompt` says. `prompt=create` starts on Talk Fuse's sign-up page.
- **The page.** It says "You will go back to the Ace Rig app on this computer", and lets its form post on to `http://127.0.0.1:*` for this client only.
- **No web origin.** A `/token` request for `ace-rig` that carries any `Origin` header is answered 401 `invalid_client`. So `/token`, `/userinfo` and `/revoke` are called from Rust with no `Origin`, as this design already has it.
- **What the listener gets.** A plain `GET /signin?code=...&state=...`, or `GET /signin?error=...&error_description=...&state=...`. The listener has to handle the second as well: check `state` first, then say on its page and on the Account page that the sign-in did not happen, and stop listening.
- **Lifetimes** are the standard ones: access one hour, a rotating refresh token, 14 days from the start. So Ace Rig says "Signed out after 14 days, sign in again", as the Refreshing section has it.
- **Tested there** with 111 checks of the provider and a run over HTTP on the local site. Not against a real Tauri listener.

Whether it is live can be seen without signing in: `GET /authorize` with `client_id=ace-rig` answers with something other than the "Unknown app" page.

## What this design does not know

- When the `ace-rig` client goes live. Until then sign-in can only be written against a stand-in server.
- Anything about the sync and market addresses beyond the proposal here. Talk Fuse has not designed them.
- How the approval screen names scopes it has not met. `rig:sync` and `rig:publish` need sentences a member understands.
- None of the flow has run against the real server, which is not live.

## Questions for the owner

1. **Loopback or custom scheme?** I recommend loopback on `127.0.0.1` with the port ignored. May the single sign-on session make that change and add the `ace-rig` client?
2. **The 14 days.** Should a desktop sign-in last longer or slide, or is signing in again every fortnight acceptable?
3. **Free only?** If themes may ever be sold, the market needs payments and a way to say who owns what, and that is a different project.
4. **What may a private sync carry?** Looks and behaviour are proposed. Should the WSL presets and the game rules go too? The rules say which games are on the PC. I propose that pins and dashboard keys never sync.
5. **By hand or by itself?** By hand first is proposed, with "keep in step" as a later switch that starts off.
6. **Moderation.** Who looks at published themes, and do they show before or after that?
7. **Pictures.** Are wallpaper videos and skin pictures wanted in themes at some point, given what they cost AceHost in storage and moderation?
8. **Words.** "Talk Fuse" or "TalkFuse" in Ace Rig's pages, and are "theme" and "setup" the right names for the two things?
9. **Where this file lives.** It is in `rig/docs/` as asked. The other design documents (`DOCK.md`, `STYLING.md`, `PLAN.md`) are in `docs/` at the top of the repository. Say if it should move.
10. **Ask every time?** Should Talk Fuse show its approval screen at every Ace Rig sign-in, so that no other program on the PC can get a token silently? I recommend yes.

## Built so far

Piece 1, a whole theme or setup as a file, is merged and installed: pull requests 95 and 99 (`rig/src-tauri/src/setup.rs`). It holds Ace Rig's own look, the window look, the kept colours, the dock layout, the taskbar's size and shape, the wallpaper scene, the dashboard pages and the behaviour.

Piece 3, the `ace-rig` client, is built on the Talk Fuse side and not live. Piece 4, sign-in in Ace Rig, is not started.
