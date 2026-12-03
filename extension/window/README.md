<div align="center">

<img src="https://raw.githubusercontent.com/y5ez3g/facadecode/main/extension/media/icon.png" alt="Facade Code" width="96">

# Facade Code Window Component

**The part of Facade Code that runs on your own computer.**

[![Website: facadecode.com](https://img.shields.io/badge/Website-facadecode.com-335e78?style=flat)](https://facadecode.com)
[![Facade Code: install](https://img.shields.io/badge/Facade%20Code-install-335e78?style=flat)](https://marketplace.visualstudio.com/items?itemName=facade.facadecode)
[![GitHub: y5ez3g/facadecode](https://img.shields.io/badge/GitHub-y5ez3g%2Ffacadecode-335e78?style=flat)](https://github.com/y5ez3g/facadecode)

</div>

> **The Facade Code extension and this component always install together.** Install the [Facade Code extension](https://marketplace.visualstudio.com/items?itemName=facade.facadecode) (also on [Open VSX](https://open-vsx.org/extension/facade/facadecode)) and VS Code installs this component alongside it; installing this component installs the Facade Code extension too. On its own it shows nothing.

## What it does

- **Knows each window across reloads.** It gives every VS Code window an identity that survives a reload, so Facade Code can tell a window's earlier agent tabs from the ones it opens now.
- **Closes stale agent tabs.** When a remote window reconnects or the extension restarts, the agent tabs of before stay open with nothing behind them. Once Facade Code has opened the agents' tabs again, this component closes the stale ones. It never closes a terminal of your own.
- **Runs on your computer.** It always runs on your own computer, even for a remote window. It has no interface of its own.

## If it is missing or turned off

Facade Code works without it: your agents keep running, and their cards and tabs come back as usual. Only stale agent tabs stay open after a remote window reconnects or the extension restarts, and nothing says so. To have them closed, install or enable this component, then reload the window.

## License

MIT. See [`LICENSE.txt`](https://github.com/y5ez3g/facadecode/blob/main/extension/LICENSE.txt) and [`ThirdPartyNotices.txt`](https://github.com/y5ez3g/facadecode/blob/main/extension/ThirdPartyNotices.txt).

<sub>Facade Code is an independent product and is not affiliated with, endorsed by, or sponsored by the providers of the third-party tools shown. All third-party trademarks and logos belong to their respective owners.</sub>
