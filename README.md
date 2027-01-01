# Pioneer Engine

Run your AI coding agents side by side in one browser workspace, let them hand work to each other, and keep persistent local memory on your own Linux machine. Everything installs inside your home folder (`~/.pioneer`) and runs locally under your own user account, with no Pioneer cloud account.

![The Pioneer Engine workspace: a chat with a coding agent beside the project's files and a formatted README](https://pioneer-engine.com/manual/images/04-split.png)

[Website](https://pioneer-engine.com) · [Manual](https://pioneer-engine.com/manual/) · [Latest Release](https://github.com/Grey-Wizard-Field-Guide/pioneer-engine/releases/latest)

## Quick Install (Linux)

```sh
curl -fsSL https://github.com/Grey-Wizard-Field-Guide/pioneer-engine/releases/latest/download/install.sh | sh
```

This downloads the `pioneer` setup menu, verifies the download, installs it to `~/.pioneer/bin/pioneer`, and opens the menu. Choose **Install** and follow the prompts (full guide at [pioneer-engine.com/manual](https://pioneer-engine.com/manual/)).

## New in 0.1.4 for Linux

This Linux release updates the Editor and Gateway. The installer now shows the
download address when you use a custom version list and warns about plain HTTP.
The Memory and Model Manager programs are unchanged.

- Agents can list and send mail with built-in tools. The Gateway supplies the sender's name.
- Agents can search and read saved memory through the Gateway. Privacy mode filters results returned through the Gateway. An agent that connects directly to the Memory store’s local port bypasses that filter.
- Dictation into every text field is an optional prototype, off by default, under **Settings > Prototypes**. Dictation in the message box works as before. This release fixes transcription errors on older AVX2 processors.
- You can steer Claude and Codex while they work. This release fixes problems with pending messages when a connection drops.
- Sandboxed Rust builds can use the temporary folder required by the compiler cache.
- The embedded Pioneer Hub no longer depends on SQLite.

> **Early release (`0.1.4`):** Pioneer Engine is very early software, and we expect plenty of things to be in flux and change as it grows. As we update it, we will do our best to provide migration paths forward for the memory you are building.
>
> **Requirements:** Linux on **Ubuntu 24.04, Debian 13, Fedora 40, or newer** for the Editor (Ubuntu 20.04, Debian 11, or newer for a memory-only machine). macOS and Windows are not supported.
>
> **Hardware (optional local models):** The Editor and raw chat saving need no GPU. For local summaries and search, we suggest a GPU with at least **8 GB of VRAM** (a smaller card is not used; the models then run on the CPU). Without a GPU, you can point memory processing at any OpenAI-compatible endpoint (a server on your network or a cloud provider), or fall back to CPU (works, though summaries and search indexing are heavy and slow).

## Opening the Editor

After install finishes, open `http://127.0.0.1:8700` on the same machine, or run `pioneer open`. To use the Editor from another computer over SSH:

```sh
ssh -L 8799:127.0.0.1:8700 <you>@<this-machine>
# Then open http://127.0.0.1:8799
```

## What It Installs & Supported Agents

Install all three parts on one machine (recommended), or put the Editor on your workstation and the Memory store on another Linux machine:

| Part | What it does |
| --- | --- |
| **Editor** (`127.0.0.1:8700`) | Browser workspace for your coding agents; chats keep running after you close the browser |
| **Memory store** (`127.0.0.1:8701`) | Saves every chat locally with no model needed and serves searchable memory (includes Pioneer Model Manager) |
| **Memory builder** (`127.0.0.1:8702`) | Summarizes and indexes saved chats for recall (must run on the same machine as the Memory store) |

Pioneer Engine bundles no AI models and never signs in to agents for you. It connects to the coding agents you already install and pay for:

| Agent | Provider | Command | Minimum version |
| --- | --- | --- | --- |
| Claude Code | Anthropic | `claude` | `2.1.322` |
| Codex | OpenAI | `codex` | `0.166.0` |
| Antigravity | Google | `agy` | `1.5.17` |
| OpenCode | OpenCode | `opencode` | `1.0.0` |

You can also add custom agents as `.toml` files in `~/.pioneer/agents/` (see the [manual](https://pioneer-engine.com/manual/)).

## Security & Current Limits

- **Local only by default, no login:** Every service listens on `127.0.0.1` only. Anyone who can use this computer can open your Editor. Each service has an opt-in **Reachable from your other machines** switch (off by default); turning it on lets anyone on that network run agents as your user or read/change your memory. Use it only on a private network you trust (such as Tailscale), never on public Wi-Fi.
- **Folder protection is opt-in:** Restrict each agent to its own project folder under **Settings > Permissions** (off by default).
- **Mailboxes, secrets & local storage:** Agents use the Gateway to send mail. Keep the mailbox folder private to your user and give each chat its own mailbox to receive replies. All local Pioneer services share `~/.pioneer/secrets`, internal local storage ports stay on `127.0.0.1` with no login of their own, and the Memory builder must run on the same machine as the Memory store.

## Optional Local Models & Cost Control

Memory saves every chat with no extra model configured. Under **Settings > Model services**, you can turn on free local models via **Pioneer Model Manager** (~3.4 GB for summaries and search; ~660 MB for optional `Ctrl+Space` voice dictation, downloading nothing until you review and accept the licenses) or connect any OpenAI-compatible service. The menu checks required libraries before downloading. Model Manager checks that the GPU works at startup.

**Schedule and cost control:** New chats are processed hourly for summaries and search. Once a night at 3 a.m. local time, cleanup catches up on up to **3 older chats** by default (capped at **500 model calls per job**) so paid APIs do not run away, though separate nightly indexing can embed more conversations and clicking **Run memory now** is not limited to 3.

## Back Up Your Memory

In the Editor, open **Settings > Memory**, choose a backup folder and press **Back up now**, or use a terminal:

```sh
pioneer backup --new /path/to/folder        # the first time; later: pioneer backup
pioneer verify /path/to/folder/<backup>     # check that a backup is whole
pioneer restore /path/to/folder/<backup>    # bring it back
```

A restore keeps the memory you have now beside the restored one, and puts it back if anything fails. Backups are not encrypted, so keep them private; they leave out your keys.

## "Wait, what are you selling me?"

Right now, nothing. Pioneer Engine is free, open source under Apache-2.0, runs on your own machine, and requires no Pioneer account. If we ever head in a direction you don't like, you have the full source code to fork and run on your own terms.

Down the road, we are exploring optional services to help people get up and running with AI safely. Earning and keeping your trust comes first: anything we offer in the future will be built to strengthen your digital sovereignty and privacy, never to lock in your data or charge rent on software you already run locally.

<details>
<summary><strong>Technical details: required libraries, mirrors, and building from source</strong></summary>

- **Platform & Linux C library floor:** Tested on Linux x86_64; Editor requires glibc 2.39+ (Ubuntu 24.04, Debian 13, Fedora 40+), memory-only machines require glibc 2.31+ (Ubuntu 20.04, Debian 11+). Background services run under `systemd --user` (`~/.pioneer`, `0700`; config and secrets `0600`).
- **Linux file protection:** Uses Linux Landlock under **Settings > Permissions**. Install `xdg-dbus-proxy` if an agent signs in via desktop keyring; full desktop-bus blocking requires Landlock ABI 9+ (Linux 7+), while older kernels remove the bus address from the agent's environment only.
- **Required libraries for local models:** The menu checks required libraries before downloading. Model Manager checks that the GPU works at startup.

| Library | Ubuntu / Debian | Fedora | Arch |
| --- | --- | --- | --- |
| `libgomp.so.1` (OpenMP) | `sudo apt install libgomp1` | `sudo dnf install libgomp` | `sudo pacman -S gcc-libs` |
| `libssl.so.3` (OpenSSL 3) | `sudo apt install libssl3` | `sudo dnf install openssl3-libs` | `sudo pacman -S openssl-3` |
| `libvulkan.so.1` (GPU) | `sudo apt install libvulkan1 mesa-vulkan-drivers` | `sudo dnf install vulkan-loader mesa-vulkan-drivers` | `sudo pacman -S vulkan-icd-loader` + `vulkan-radeon` / `vulkan-intel` |

*(NVIDIA GPUs use NVIDIA's own Vulkan driver instead of `mesa`, `radeon`, or `intel` packages. Local dictation uses NVIDIA Parakeet TDT 0.6B v3 under CC-BY-4.0, ~1.4 GB RAM active / ~85 MB after 30 min idle, and requires HTTPS in a remote browser.)*

- **Pinning a release or mirror (`PIONEER_VERSIONS`):** Every download is verified against its pinned SHA-256 in the release manifest (except Claude Code and Codex ACP adapters fetched at pinned versions via `npx`).

```sh
curl -fsSL https://github.com/Grey-Wizard-Field-Guide/pioneer-engine/releases/latest/download/install.sh | PIONEER_VERSIONS=https://<mirror>/0.1.4.toml sh
```

- **Build from source:** Requires Rust via [rustup](https://rustup.rs), a C compiler, and `zstd` for tests (`cargo build --release --locked` and `cargo test --release --locked`). See [`examples/config.example`](examples/config.example), [`examples/secrets.example`](examples/secrets.example), and the [manual](https://pioneer-engine.com/manual/) for full configuration and troubleshooting.

</details>

## Repositories

Pioneer Engine `0.1.4` consists of four Apache-2.0 repositories:

| Repository | Role |
| --- | --- |
| [pioneer-engine](https://github.com/Grey-Wizard-Field-Guide/pioneer-engine) *(this repo)* | Front door: 1-line installer, `pioneer` setup menu, and unified releases |
| [pioneer-gateway](https://github.com/Grey-Wizard-Field-Guide/pioneer-gateway) | Browser Editor and local background service for running coding agents side by side |
| [pioneer-memory](https://github.com/Grey-Wizard-Field-Guide/pioneer-memory) | Local Memory store, Memory builder, and `dt` memory client |
| [pioneer-modelmanager](https://github.com/Grey-Wizard-Field-Guide/pioneer-modelmanager) | Optional local model runner for summaries, search, and voice dictation |

## License

Apache-2.0 ([`LICENSE`](LICENSE)). Third-party notices: [`NOTICE`](NOTICE), [`THIRD-PARTY.md`](THIRD-PARTY.md), and the `notices-0.1.4.tar.zst` archive in each release.
