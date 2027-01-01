#!/bin/sh
# Pioneer Engine's one install line:
#   curl -fsSL https://github.com/Grey-Wizard-Field-Guide/pioneer-engine/releases/latest/download/install.sh | sh
#
# Checks this machine, downloads the `pioneer` menu for it from the release's version list, checks it
# against the list's sha256, puts it in ~/.pioneer/bin, links ~/.local/bin/pioneer and opens the menu.
# A download that does not match its checksum stops here with nothing installed.
#
# PIONEER_VERSIONS  the version list to install from (https://, http:// or file://); the release's own
#                   list by default.
# PIONEER_NO_MENU=1 install the menu without opening it (tests).
set -eu

# Filled in when a release is cut (tools/build-dev.sh): the downloads of this release, on pioneer-engine's GitHub release.
RELEASE_LINK="__RELEASE_LINK__"
RELEASE="0.1.4"
# The product's public name, on this script's headline only; the command it installs stays `pioneer`.
NAME="Pioneer Engine"

say() { printf '%s\n' "$*"; }
fail() { printf 'Pioneer: %s\n' "$*" >&2; exit 1; }
# One download. An https:// address stays on https through every redirect; http:// and file:// (test mirrors) as given.
download() {
    case "$1" in
        [Hh][Tt][Tt][Pp][Ss]://*) curl -fsSL --proto '=https' --proto-redir '=https' "$1" -o "$2" ;;
        *) curl -fsSL --proto '=http,https,file' --proto-redir '=http,https' "$1" -o "$2" ;;
    esac
}

# Everything runs from main, called on the last line: a download cut short runs nothing.
main() {
    LIST="${PIONEER_VERSIONS:-}"
    if [ -z "$LIST" ]; then
        case "$RELEASE_LINK" in
            __*) fail "this copy of install.sh names no release; set PIONEER_VERSIONS to a version list" ;;
        esac
        LIST="$RELEASE_LINK/$RELEASE.toml"
    else
        # Always said, before anything is fetched, whole and on the error stream: no setting turns it off.
        # Plain characters only: others can hide or reorder what the screen shows.
        [ "$(printf '%s' "$LIST" | LC_ALL=C tr -d ' -~' | wc -c)" -eq 0 ] ||
            fail "the address in PIONEER_VERSIONS holds a character that is not plain ASCII. Nothing was installed."
        printf 'WARNING: installing from the address in PIONEER_VERSIONS, not from the published release:\n  %s\n' "$LIST" >&2
        case "$LIST" in
            [Hh][Tt][Tt][Pp]://*) printf 'WARNING: http:// is not protected. Anyone between this machine and that address can change what is installed.\n' >&2 ;;
            [Hh][Tt][Tt][Pp][Ss]://* | [Ff][Ii][Ll][Ee]://*) ;;
            *) fail "the address in PIONEER_VERSIONS must start with https://, http:// or file://. Nothing was installed." ;;
        esac
    fi

    # This machine.
    [ "$(uname -s)" = Linux ] || fail "$NAME $RELEASE runs on Linux only."
    ARCH="$(uname -m)"
    command -v curl >/dev/null 2>&1 || fail "curl is needed."
    command -v sha256sum >/dev/null 2>&1 || fail "sha256sum is needed."
    [ -n "${HOME:-}" ] || fail "HOME is not set."

    # The C library the services are built against: the Gateway Service needs glibc 2.39 or newer (Ubuntu 24.04,
    # Debian 13, Fedora 40 and later), the memory 2.31 (Ubuntu 20.04, Debian 11 and later). The menu itself runs
    # anywhere.
    GLIBC="$( (getconf GNU_LIBC_VERSION 2>/dev/null || ldd --version 2>/dev/null | head -n1) | grep -o '[0-9][0-9]*\.[0-9][0-9]*' | head -n1)"
    glibc_at_least() {
        [ -n "$GLIBC" ] || return 1
        [ "${GLIBC%%.*}" -gt "${1%%.*}" ] && return 0
        [ "${GLIBC%%.*}" -eq "${1%%.*}" ] && [ "${GLIBC#*.}" -ge "${1#*.}" ]
    }
    if ! glibc_at_least 2.31; then
        HAVE="not glibc"; [ -z "$GLIBC" ] || HAVE="glibc $GLIBC"
        fail "this machine's C library is $HAVE; $NAME needs glibc 2.31 or newer for the memory (Ubuntu 20.04, Debian 11 or later) and 2.39 or newer for the Editor (Ubuntu 24.04, Debian 13, Fedora 40 or later). Nothing was installed."
    fi
    NOTE_GLIBC=""
    if ! glibc_at_least 2.39; then
        NOTE_GLIBC="This machine has glibc $GLIBC: the memory runs here; the Editor needs glibc 2.39 or newer (Ubuntu 24.04, Debian 13, Fedora 40 or later)."
    fi

    TMP="$(mktemp -d)"
    trap 'rm -rf "$TMP"' EXIT INT TERM

    download "$LIST" "$TMP/list.toml" || fail "cannot read the version list at $LIST"

    # The menu's entry for this machine type: [parts.pioneer.machines.<uname -m>] url / sha256.
    field() {
        awk -v sec="[parts.pioneer.machines.$ARCH]" -v key="$1" '
            $0 == sec { inside = 1; next }
            /^\[/     { inside = 0 }
            inside && $1 == key { sub(/^[^"]*"/, ""); sub(/".*$/, ""); print; exit }
        ' "$TMP/list.toml"
    }
    URL="$(field url)"
    SUM="$(field sha256)"
    [ -n "$URL" ] && [ -n "$SUM" ] || fail "the version list has no Pioneer menu for $ARCH."

    say "$NAME $RELEASE · Linux, $ARCH"
    say "  Downloading the menu"
    download "$URL" "$TMP/pioneer" || fail "the download from $URL failed; nothing was installed."
    GOT="$(sha256sum "$TMP/pioneer" | cut -d' ' -f1)"
    if [ "$GOT" != "$SUM" ]; then
        fail "the menu's download does not match the checksum in the version list. Nothing was installed."
    fi
    say "  ✓ checksum matches"

    # Into ~/.pioneer, owner-only.
    umask 077
    mkdir -p "$HOME/.pioneer/bin"
    chmod 700 "$HOME/.pioneer"
    install -m 755 "$TMP/pioneer" "$HOME/.pioneer/bin/pioneer.new"
    mv -f "$HOME/.pioneer/bin/pioneer.new" "$HOME/.pioneer/bin/pioneer"
    # The version list the programs on this machine come from (kept if parts are already installed from one).
    if [ ! -f "$HOME/.pioneer/release.toml" ]; then
        install -m 600 "$TMP/list.toml" "$HOME/.pioneer/release.toml"
    fi
    say "  ✓ installed ~/.pioneer/bin/pioneer"
    # ~/.local/bin/pioneer points at it: made if absent, left alone if it already does, never put over anything else.
    RUN="pioneer"
    MENU="$HOME/.pioneer/bin/pioneer"
    LINK="$HOME/.local/bin/pioneer"
    mkdir -p "$HOME/.local/bin"
    if [ -L "$LINK" ] && [ "$(readlink "$LINK")" = "$MENU" ]; then
        :
    elif [ -e "$LINK" ] || [ -L "$LINK" ]; then
        say "  ~/.local/bin/pioneer is already something else, so it was left as it is."
        RUN="\"$MENU\""
    else
        ln -s "$MENU" "$LINK"
    fi
    [ -z "$NOTE_GLIBC" ] || say "  $NOTE_GLIBC"
    case ":${PATH-}:" in
        *":$HOME/.local/bin:"*) ;;
        *)
            say "  ~/.local/bin is not on your PATH yet; it is after you log in again."
            RUN="\"$MENU\""
            ;;
    esac

    if [ "${PIONEER_NO_MENU:-}" = 1 ]; then
        say "To open the menu, run: $RUN"
        exit 0
    fi
    # The script itself came in on standard input, so the menu reads the terminal directly.
    if [ -r /dev/tty ] && ( : </dev/tty ) 2>/dev/null; then
        rm -rf "$TMP"; trap - EXIT INT TERM
        exec "$MENU" </dev/tty >/dev/tty
    fi
    say "To open the menu, run: $RUN"
}

main "$@"
