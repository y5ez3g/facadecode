# Release notes and changelogs

Facade Framework and Facade Extension follow the same rules. Readers should be able to see what changed, whether it
affects them, and how to install it.

The layout of the release page is modeled on the releases of [uv](https://github.com/astral-sh/uv/releases),
[GitHub CLI](https://github.com/cli/cli/releases) and [Bun](https://github.com/oven-sh/bun/releases).

## Where each text goes

| Place | What it holds |
| --- | --- |
| [GitHub Release](https://github.com/y5ez3g/facadecode/releases) | Both products: a short summary of one version and how to install it. For Facade Framework it is the only place. |
| [`extension/vscode/CHANGELOG.md`](../../extension/vscode/CHANGELOG.md) | Facade Extension in VS Code, for the stores: every version, newest first, at most five entries each |
| [`extension/jetbrain/CHANGELOG.md`](../../extension/jetbrain/CHANGELOG.md) | Facade Extension in JetBrains IDEs, by the same rules. The build puts the section of its version into the plugin as its change notes, and fails without one |
| Changelog tab on VS Code Marketplace | `extension/vscode/CHANGELOG.md` from the published VSIX. Later edits appear only with the next published version. |

## Changelog

Only Facade Extension keeps changelogs, one for VS Code and one for JetBrains IDEs.

```markdown
# Changelog

## 0.0.2

- Each remote agent now shows its machine's name beside it.
- Kiro now submits long messages that used to stay in its input box.
- **Breaking:** **Copy Agent Reference** is removed. Run `facade list` to see each agent's reference.
```

This example shows the format only. Its entries are not real changes.

- **Heading.** Use the version alone, such as `## 0.0.2`. The [release script](../../extension/vscode/scripts/release.mjs)
  looks for exactly this line in the Extension changelog of the tagged commit. A change goes straight into the section
  of the version it will ship in, which the first change of a version adds. There is no `## Unreleased` section, no
  date and no groups.
- **At most five entries.** Pick the changes people will notice most, and combine related ones. A version with fewer
  changes has fewer entries; don't pad it.
- **Good news first.** Start with what is new, then what works better. Put a breaking change or a removal last, marked
  `**Breaking:**`, and say what stops working and what to do instead.
- **Links.** Leave out pull requests. The last entry may link to the documentation for the full list of changes.

## How to write an entry

For Facade Framework, the entries come from the version's records in the
[change register](../framework/changes/README.md): each listed record gives one entry, `**Component:** Title`, under
the section its type names ([REL-21](../framework/release/process.md#pre-release)).

- Write plain sentences that read well aloud, one or two for each entry, as release notes rather than a log.
- Say what changed for the person, then stop. Leave the cause and design to the pull request.
- For a change to one CLI or platform, name it early: "Codex agents no longer...", "On Windows, ...".
- Give numbers only from measurements the documentation publishes, such as the stress tests in Performance.
- Leave out refactoring, tests, CI and internal tools unless they change what people use.
- Avoid advertising words such as "blazing fast" or "maximum performance".
- Never include usernames, local paths, machine names, IP addresses or internal test numbers.

| | Entry |
| --- | --- |
| Before | **Drag selection works in Claude Code's fullscreen layout.** A drag in an agent's terminal no longer selects nothing after a few seconds without typing. Claude Code writes its mouse settings again with the first input after five seconds, and … |
| After | Selecting text by dragging in Claude Code's fullscreen layout works again after a few seconds without typing. |

## GitHub Release

The title is the product and version: `Facade Framework 0.0.2` or `Facade Extension 0.1.6`.

The JetBrains plugin has trial versions of its own, such as `Facade Code for JetBrains 0.0.1` from the tag
`jetbrains/0.0.1`. The workflow [JetBrains checks](../../.github/workflows/jetbrains-check.yml) puts the ZIP that
passed its checks on a Pre-release (JB-44). A trial is not in JetBrains Marketplace, and people install its ZIP
themselves.

**A person decides what it says.** The release workflow adds only the title and files and leaves the text empty. Once
the product owner approves the text, add it to the GitHub Release. A publish run stops before uploading anything if
the text is still empty, and it never changes the text.

**Keep the page short.** Aim for 150 words outside code blocks, and never go over 200. For Facade Extension, the full
list of changes belongs in the documentation, which its changelog's last entry may link. Use these parts, in this
order, and leave out any that would be empty.

1. **Opening.** One or two sentences on what matters most. Put security fixes first.
2. **What's new.** Up to five points on what people will notice most. Combine related fixes into one point.
3. **Known issues.** Leave this out unless the product owner asks for it. If it is included, use four sentences or
   fewer and link to the fixes.
4. **Install.** Only the standard commands below.

Leave out the date, checksums, source commit and build details. The release page already shows the date, tag, commit
and files.

**A product's first release introduces the product.** Say what it is, what people can do with it and how to start. Use
these parts instead: **Opening**, **What it does**, **Install** and **Quick start**.
Don't list the work that led up to the release, or compare it with versions that were never formally released. Mention
another product only if people can already use the two together.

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

VS Code extension releases link to VS Code Marketplace and Open VSX. They also explain how to install the VSIX files on
the release page. JetBrains trial release notes explain how to use **Install Plugin from Disk…**.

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
- For Facade Extension, change `extension/vscode/CHANGELOG.md` first, then shorten the GitHub text to match this standard.
- Remove dates, checksums, source commits and build details from the GitHub text.
- Get the product owner's approval before changing GitHub.
