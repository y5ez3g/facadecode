# Security policy

This policy says what counts as a security vulnerability in Facade Code, how to report one, and what happens after you
report it. Facade Code's three products, Facade Framework, Facade Extension and Facade IDE, are developed in the open
at [github.com/y5ez3g/facadecode](https://github.com/y5ez3g/facadecode).

**Please do not report security vulnerabilities through public issues or pull requests.** Report them privately, as
[Report a vulnerability](#report-a-vulnerability) says.

## Scope

This policy covers Facade Code's products as this repository builds and releases them:

- Facade Framework: the `facade` and `facade-mcp` programs, the services they run, and their install scripts;
- Facade Extension: the workspace extension and its Window Component, on VS Code Marketplace, Open VSX and GitHub
  Releases;
- Facade IDE, including the VS Code code it ships;
- the workflows that build, sign and release them, and the release mirror that serves `facadecode.com/install.sh`,
  `facadecode.com/install.ps1`, `facadecode.com/facade-framework-version.txt` and the files under
  `facadecode.com/releases/`.

The rest of the facadecode.com site is out of scope.

Report anything that lets someone do what the products' specifications say they cannot, starting with Facade
Framework's [security model](docs/framework/spec/security.md). For example:

- another OS user reaches your Facade services, their socket or pipe, or your agents' run files;
- an agent, a Guest or another MCP client acts as a different agent, or reaches agents outside its creation tree
  through Facade's tools while YOLO is off;
- a run token or another credential is kept or shown where the security model says it never is, such as the store,
  launch notes or logs;
- `facade machine` adds or removes an `authorized_keys` line that is not Facade's own;
- Facade Extension's panel shows words from a CLI, an agent or a folder as HTML or a command link instead of plain
  text, or loads anything but its own bundled files;
- Facade Extension sends data off your machine other than through Facade Framework;
- a released file differs from the one the release workflow built and checked.

These are documented design, not vulnerabilities, as the security model's
[Not done](docs/framework/spec/security.md#not-done) and
[Why it works this way](docs/framework/spec/security.md#why-it-works-this-way) explain:

- **YOLO, on by default.** Agents run without their CLIs' approval prompts, and any agent can find, message, stop, read
  and type into every managed agent Facade Code can reach. This is how agents work together. Turn `yolo` off in the
  `facade.json` of your Facade home to keep each CLI's own approvals and sandbox, and to limit each agent to its own
  creation tree.
- **YOLO off is not a sandbox.** It limits Facade's tools. A CLI that can run commands can still run `facade`, which
  acts as you.
- **Code that runs as your OS user.** The OS user is the boundary: any process that runs as you can open Facade's
  services and read its run files.
- **Connected machines.** Machines you connect trust each other as fully as their SSH logins do, and the key that
  `facade machine add` installs allows a full login.
- **Third-party software.** Agent CLIs such as Claude Code and Codex, VS Code, other extensions and dependencies are
  their vendors' responsibility: report a problem in them to the vendor. Report it here when Facade Code makes it
  exploitable or ships an affected version.

Weaknesses that are known but not yet decided are listed under the security model's
[Inconsistencies and open questions](docs/framework/spec/security.md#inconsistencies-and-open-questions), such as run
tokens on command lines. Report one of them when you can show more than is listed there.

## Supported versions

Security fixes come in a new release of each affected product. Only the latest stable release is supported; a GitHub
Pre-release is a candidate for testing.

| Product | Supported | Where it is released |
| --- | --- | --- |
| Facade Framework | the latest stable release | [GitHub Releases](https://github.com/y5ez3g/facadecode/releases), also through its install script |
| Facade Extension | the latest stable release | VS Code Marketplace, Open VSX and GitHub Releases |
| Facade IDE (preview) | the latest stable release | GitHub Releases |

Each Facade Extension package carries the Facade Framework release its manifest names, so Facade Extension's users get
a Facade Framework fix in a new Facade Extension release.

## Report a vulnerability

Report it privately through GitHub: open the repository's
[vulnerability report form](https://github.com/y5ez3g/facadecode/security/advisories/new), or choose **Report a
vulnerability** on its [security advisories](https://github.com/y5ez3g/facadecode/security/advisories) page. Only you,
the repository owner and the people the owner asks to help can read the report.

Include what you can of:

- the product and version, found as [Bugs and ideas](CONTRIBUTING.md#bugs-and-ideas) shows, and your operating system;
- what an attacker can do, and what they need first, such as access to your machine or your OS account;
- how to reproduce it, as briefly as you can, with a proof of concept if you have one;
- the settings it depends on, such as whether YOLO is on, which agent CLIs run, and which machines are connected;
- for a vulnerable dependency or VS Code code, which release ships it and how Facade Code reaches it.

Leave out real tokens, keys and other people's data.

## What happens next

1. **You get a first reply** in the report within 7 days. If you hear nothing by then, comment on the report again; if
   that stays unanswered, open an issue that says a report is waiting for a reply, and leave every detail of the
   vulnerability out of it.
2. **The owner assesses the report** with you: whether it is a vulnerability, how severe it is and which versions it
   affects. If it is not a vulnerability, you are told why.
3. **The fix is prepared in private** and released in a new version of each affected product. The aim is a release
   within 90 days of your report.
4. **The fix and the advisory are published together**, once a release carries the fix. See
   [Disclosure and advisories](#disclosure-and-advisories).

## Disclosure and advisories

Facade Code follows coordinated disclosure: please keep the vulnerability private until its advisory is published. If
no release fixes it within 90 days of your report, the owner agrees on a publication date with you.

The advisory names the affected and the fixed versions and, where one applies, a CVE ID, which the owner requests from
GitHub, a CVE Numbering Authority. Published advisories are on the repository's
[security advisories](https://github.com/y5ez3g/facadecode/security/advisories) page, and the release notes list
security fixes first.

## Safe harbor

If you research and report a vulnerability in good faith under this policy, the owner will not take legal action
against you for it. Good faith means that you:

- test only on machines, accounts and agents that are yours, or that you have permission to use;
- run your experiments in a temporary Facade home, never against other people's agents, machines or data;
- stop once you have shown the vulnerability, and keep nothing you came across that is not yours;
- keep the vulnerability private until its advisory is published or the date you agreed on comes.

## Credit

The advisory credits you as the reporter, unless you ask not to be named.
