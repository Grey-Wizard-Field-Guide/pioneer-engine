# Pioneer Engine {version}

Run your AI coding agents side by side in one browser workspace, let them hand work to each other, and keep persistent local memory on your own Linux machine. This release adds memory backups, projects that hold every chat, and named agents.

[Website](https://pioneer-engine.com) · [Manual](https://pioneer-engine.com/manual/) · [Getting started](https://pioneer-engine.com/manual/getting-started.html)

## Install (Linux)

```sh
curl -fsSL {release_link}/install.sh | sh
```

The `pioneer` setup menu opens; choose **Install**. Everything runs locally under your own user account inside `~/.pioneer`, with no Pioneer account required.

## Update from 0.1.0

1. Open `pioneer` and choose **Update**. Running agents stop while it updates, so let them finish first.
2. **Open `pioneer` once more afterwards.** This second start updates your memory's storage settings and restarts the memory once.

The second step matters. In 0.1.0, attachments can fail to save; the new storage settings fix that. They also turn off the anonymous usage statistics that SeaweedFS, the storage we include, sends to its makers by default.

## New in {version}

- **Back up and restore your memory:** Set a backup folder under **Settings > Memory**, back up with one click or once a day, or use `pioneer backup`, `pioneer verify` and `pioneer restore`. A restore keeps the memory you have now, and puts it back if anything fails. Backups are not encrypted. They leave out your keys but hold every saved chat and attachment in full, so keep the backup folder as private as `~/.pioneer/data`. Restore only backups you made yourself.
- **Every chat belongs to a project:** The first start makes a project called **Default** and moves your unassigned chats into it. Nothing is deleted, and you can move chats to other projects.
- **Agent Roster & Roll:** Give agents a name, a role and standing instructions, and start a new agent from a conversation you already have. The new Getting started chapter in the manual walks through it.

These three are on for everyone. To turn one off, add its line to `~/.pioneer/config`, then run `systemctl --user restart pioneer-gateway` (running agents stop):

```toml
[dev_flags]
memory-backup-ui = false
project-first-workspaces = false
roll-agent-preview = false
```

Three prototypes are off until you turn them on under **Settings > Prototypes**. Expect rough edges.

- **Agent build resource limits:** Keeps heavy agent builds from slowing down your desktop, with CPU, memory and swap limits. The memory and swap limits need systemd. The Rust build queue does not cover `cargo` from a standard rustup install (`~/.cargo/bin`). Once it is on, choose Quiet, Balanced or Fast under **Settings > Harnesses**. It covers chats started or restarted after that.
- **Workspace Zoom:** Keeps many split chats readable on one screen.
- **2D Map Debugger & Round Table:** Draws maps of your code. It needs a separate map service that is not included.

Every change, part by part: [installer and commands](https://github.com/Grey-Wizard-Field-Guide/pioneer-engine/blob/v{version}/CHANGELOG.md), [Editor](https://github.com/Grey-Wizard-Field-Guide/pioneer-gateway/blob/v{version}/CHANGELOG.md) and [memory](https://github.com/Grey-Wizard-Field-Guide/pioneer-memory/blob/v{version}/CHANGELOG.md).

## What's Included

- **Editor:** A browser workspace for running Claude Code, Codex, Antigravity, OpenCode, or custom agents side by side. Sessions keep running in the background even when you close the tab. Pioneer connects to the coding agents you already install and sign in to.
- **Local Memory:** Saves every chat locally with no extra model required.
- **Optional Local Models:** Turn on free local models under **Settings > Model services > Local models** to get automatic conversation summaries and search by meaning across your history (about 3.4 GB download, only after you review and accept the licenses). The menu checks required libraries before downloading. Model Manager checks that the GPU works at startup.
- **Optional Voice Dictation:** Hold `Ctrl+Space` or click the mic button to talk to your agents. Turn on local speech-to-text under **Settings > Model services > Dictation** (about 660 MB download after you accept), or connect your own speech service.

## Opening the Editor

Open `http://127.0.0.1:8700` on the same machine, or run `pioneer open`. To use Pioneer on another computer over SSH:

```sh
ssh -L 8799:127.0.0.1:8700 <host>
# Then open http://127.0.0.1:8799
```

## Good to Know in {version}

- **Early release:** This is a very early release, and plenty of things will change as Pioneer Engine grows. We will do our best to provide migration paths forward for the memory you are building.
- **Linux only:** Requires Ubuntu 24.04, Debian 13, Fedora 40, or newer for the Editor (Ubuntu 20.04, Debian 11, or newer for a memory-only machine). macOS and Windows are not supported.
- **Hardware for optional local models:** The Editor and raw chat saving need no GPU. For local summaries and search, we suggest a GPU with at least **8 GB of VRAM** (a smaller card is not used; the models then run on the CPU). Without a GPU, you can point memory processing at any OpenAI-compatible endpoint, or fall back to CPU (works, though summaries and search indexing are heavy and slow).
- **Private to this computer, no login:** Everything stays on this computer only (`127.0.0.1`) by default, with no login screen in `{version}`. Anyone who can use this computer can open your Editor. There is an opt-in switch to allow other devices on your network (off by default); with it on, anyone on that network can run agents and commands as your user and read or change your memory; only turn it on over a private network you trust, such as Tailscale, never on public Wi-Fi.
- **Folder protection is opt-in:** You can restrict each agent to its own project folder under **Settings > Permissions** (off by default). It guards against stray file access. It is not a wall against a hostile agent: a program running on this computer, an agent included, can reach the Editor, change its settings and approve requests.
- **Passwords on approval cards:** On Ubuntu and Debian, a `sudo` command approved with a password on the card fails, even when the password is right. On Fedora and Arch it works for a single `sudo` command only; in a command with several steps, the steps before `sudo` run, then the `sudo` step fails. Run those commands in your own terminal instead.
- **No AI models are bundled (schedule & cost limits):** Your coding agents use your own accounts, and local memory models never download until you accept. Chats are saved immediately with no model needed; new chats are processed hourly for summaries and search. Nightly cleanup catches up on up to 3 older chats by default (capped at 500 model calls per job) so paid APIs do not run away, though separate indexing can embed more chats and clicking **Run memory now** is not limited to 3.
- **Other {version} limits:** Agent-to-agent mailboxes have no access gate (keep `~/.pioneer/data/mailbox` private to your user), all local services share `~/.pioneer/secrets`, internal local storage ports stay on `127.0.0.1` without their own login, and the Memory builder must run on the same machine as the Memory store.

<details>
<summary><strong>Technical details, required system libraries, and checksums</strong></summary>

- **Models:** Local summaries use Qwen3.5 4B (Apache-2.0) and search uses Qwen3 Embedding 0.6B (Apache-2.0) via `llama.cpp`; optional dictation uses NVIDIA Parakeet TDT 0.6B v3 (CC-BY-4.0, ~1.4 GB RAM active, drops to ~85 MB after 30 minutes idle, ~1 second wake). Dictation in a remote browser requires HTTPS.
- **Required libraries for local models:** OpenMP (`sudo apt install libgomp1`), OpenSSL 3 (`sudo apt install libssl3` on Ubuntu/Debian, `sudo dnf install openssl3-libs` on Fedora 45, `sudo pacman -S openssl-3` on Arch), and for GPU acceleration, the Vulkan loader plus your GPU's Vulkan driver. The menu checks required libraries before downloading. Model Manager checks that the GPU works at startup.
- **Default local ports (`127.0.0.1`):** Editor `8700`, Memory store `8701`, Memory builder `8702`, Local models `8706` (internal SeaweedFS storage ports also stay on `127.0.0.1`).
- **Linux C library floor:** Editor requires Linux x86_64 with glibc 2.39+; memory-only machines require glibc 2.31+.
- **Endpoint billing notices:** The menu flags Ollama Cloud models as billed and asks before saving endpoints that send chats off your machine and local network (a local relay can still forward to a paid provider without the menu knowing).
- **Download verification:** Every release binary's SHA-256 is pinned in `{version}.toml` and verified automatically during install. Claude Code and Codex adapters are fetched at pinned versions from npm via `npx`.
- **Offline manual & licenses:** Online at [pioneer-engine.com/manual](https://pioneer-engine.com/manual/), or offline in `pioneer-manual-{version}.tar.zst` (open `index.html`). Apache-2.0 (`LICENSE`); third-party notices in `notices-{version}.tar.zst`.
- **Source repositories:** [Grey-Wizard-Field-Guide](https://github.com/Grey-Wizard-Field-Guide): `pioneer-engine`, `pioneer-gateway`, `pioneer-memory`, and `pioneer-modelmanager`.

</details>
