# Release notes and changelogs

Facade Framework and Facade Extension follow the same rules. Readers should be able to see what changed, whether it
affects them, and how to install it.

The rules follow [Keep a Changelog 1.1.0](https://keepachangelog.com/en/1.1.0/). The layout of the release page is
modeled on the releases of [uv](https://github.com/astral-sh/uv/releases),
[GitHub CLI](https://github.com/cli/cli/releases) and [Bun](https://github.com/oven-sh/bun/releases).

## Where each text goes

| Place | What it holds |
| --- | --- |
| [GitHub Release](https://github.com/y5ez3g/facadecode/releases) | Both products: a short summary of one version and how to install it. For Facade Framework it is the only place. |
| [`extension/CHANGELOG.md`](../../extension/CHANGELOG.md) | Facade Extension only, for the stores: every version, newest first, with `## Unreleased` at the top |
| Changelog tab on VS Code Marketplace | `extension/CHANGELOG.md` from the published VSIX. Later edits appear only with the next published version. |

## Changelog

Only Facade Extension keeps a changelog.

```markdown
## Unreleased

## 0.0.2

Released on 2026-12-15.

### Added

- Show the machine name beside each remote agent. ([#130](https://github.com/y5ez3g/facadecode/pull/130))

### Fixed

- **Kiro:** Submit long messages that stayed in the input box. ([#131](https://github.com/y5ez3g/facadecode/pull/131))
```

This example shows the format only. Its entries are not real changes.

- **Heading.** Use the version alone, such as `## 0.0.2`. The [release script](../../extension/scripts/release.mjs)
  looks for exactly this line in the Extension changelog of the tagged commit.
- **Date.** On the next line, write the day the version became public as `Released on YYYY-MM-DD.` A prerelease or a
  later copy to GitHub does not set this date.
- **Groups.** Use only the groups you need, in this order: Security, Breaking changes, Added, Changed, Deprecated,
  Removed, Fixed.
- **Breaking changes.** Say what stops working and what to do instead.
- **Links.** End each entry with its pull request when there is one.

## How to write an entry

For Facade Framework, the entries come from the version's records in the
[change register](../framework/changes/README.md): each listed record gives one entry, `**Component:** Title`, under
the section its type names ([REL-21](../framework/release/process.md#pre-release)).

- Put one change in each entry, in one sentence where possible. Aim for 25 words or fewer.
- Start with a verb: Add, Show, Fix, Remove. Describe what the person will notice, then stop. Leave the cause and
  design to the pull request.
- For a change to one CLI or platform, name it first: `**Copilot:**`, `**Windows:**`.
- Give numbers only with how they were measured, such as the computer, the version and the number of agents.
- Leave out refactoring, tests, CI and internal tools unless they change what people use.
- Avoid advertising words such as "blazing fast" or "maximum performance".
- Never include usernames, local paths, machine names, IP addresses or internal test numbers.

| | Entry |
| --- | --- |
| Before | **Drag selection works in Claude Code's fullscreen layout.** A drag in an agent's terminal no longer selects nothing after a few seconds without typing. Claude Code writes its mouse settings again with the first input after five seconds, and … |
| After | **Claude Code:** Fix selecting text by dragging in the fullscreen layout after a few seconds without typing. |

## GitHub Release

The title is the product and version: `Facade Framework 0.0.2` or `Facade Extension 0.1.6`.

**A person decides what it says.** The release workflow adds only the title and files and leaves the text empty. Once
the product owner approves the text, add it to the GitHub Release. A publish run stops before uploading anything if
the text is still empty, and it never changes the text.

**Keep the page short.** Aim for 150 words outside code blocks, and never go over 200. For Facade Extension, the full
list of changes belongs in its changelog. Use these parts, in this order, and leave out any that would be empty.

1. **Opening.** One or two sentences on what matters most. Put security fixes first.
2. **What's new.** Up to five points on what people will notice most. Combine related fixes into one point.
3. **Known issues.** Leave this out unless the product owner asks for it. If it is included, use four sentences or
   fewer and link to the fixes.
4. **Install.** Only the standard commands below, then one line on supported systems.

Leave out the date, checksums, source commit and build details. The release page already shows the date, tag, commit
and files.

**A product's first release introduces the product.** Say what it is, what people can do with it and how to start. Use
these parts instead: **Opening**, **What it does**, **Install** and **Quick start**.
Don't list the work that led up to the release, or compare it with versions that were never formally released. Mention
another product only if people can already use the two together.

For a prerelease, say on the first line that it is for testing. The commands without a version still install the
stable version, so a prerelease must show only commands that name its version and build.

## Install commands

Install Facade Framework on macOS, Linux or WSL:

```sh
curl -fsSL https://facadecode.com/install.sh | sh
```

Install it on Windows, in PowerShell:

```powershell
irm https://facadecode.com/install.ps1 | iex
```

Keep both the flags and `https://` in the curl command:

- `-f` stops on an HTTP error, so the shell never runs an error page.
- `-s` hides the progress bar, and `-S` still shows errors.
- `-L` follows redirects.
- Without `https://`, curl starts with plain HTTP, and someone on the network could change the script.

Extension releases link to VS Code Marketplace and Open VSX. They also explain how to install the VSIX files on the
release page.

## Before publishing

- [ ] The GitHub text has 200 words or fewer outside code blocks.
- [ ] Each statement matches a merged pull request or commit.
- [ ] If known issues are listed, they match the open issues and pull requests.
- [ ] Every command on the page was run in a clean home on each system it names. For a new stable version, run the
      commands without a version right after publishing.
- [ ] The files, checksums, signatures, version and source commit match the release.
- [ ] The product owner approved the text.

## Changing the text of earlier releases

The text of an earlier release can be made clearer. Its version, tag, files and dates stay the same.

- Keep what was true for that version. Don't add features or fixes that came later.
- For Facade Extension, change `extension/CHANGELOG.md` first, then shorten the GitHub text to match this standard.
- Remove dates, checksums, source commits and build details from the GitHub text.
- Get the product owner's approval before changing GitHub.
