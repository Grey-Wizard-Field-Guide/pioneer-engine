# Changelog

This repository holds the installer, the `pioneer` menu and its commands. The Editor's changes are in
[pioneer-gateway](https://github.com/Grey-Wizard-Field-Guide/pioneer-gateway/blob/main/CHANGELOG.md) and the memory's in
[pioneer-memory](https://github.com/Grey-Wizard-Field-Guide/pioneer-memory/blob/main/CHANGELOG.md).

## 0.1.4

This Linux release updates the Editor and Gateway. The installer now shows the
download address when you use a custom version list and warns about plain HTTP.
The Memory and Model Manager programs are unchanged.

## 0.1.3

This version updates the Editor, the Gateway Service and the memory. The
`pioneer` menu and its commands work as they did in 0.1.2.

## 0.1.2

This version updates the Editor, the Gateway Service and the memory. The
`pioneer` menu and its commands work as they did in 0.1.1.

## 0.1.1

### Added

- `pioneer backup` copies your whole memory to a folder you choose.
  `pioneer verify` checks a backup, and `pioneer restore` brings one back.
- A restore keeps the memory you have now beside the restored one, and
  puts it back if anything fails.

### Changed

- While a backup or restore runs, Install, Update and Remove change nothing
  and ask you to try again when it is done.
- SeaweedFS, the storage we include, no longer sends anonymous usage
  statistics to its makers.

### Fixed

- Attachments could fail to save because the storage ran out of room for
  new files. After you update, open `pioneer` once more: that applies the
  new storage settings and restarts the memory once.
- Removing Pioneer with its data reported a failed step if you had never
  turned on local models.

## 0.1.0

First public release.

- One command installs Pioneer Engine on Linux, under your own user
  account.
- The `pioneer` menu installs, updates and removes each part, and sets up
  optional local models.
- Every download is checked against its published checksum.
