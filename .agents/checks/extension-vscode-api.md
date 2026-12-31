---
files:
  - "extension/vscode/src/**/*.ts"
  - "!extension/vscode/src/test/**"
  - "extension/vscode/package.json"
  - "extension/vscode/window/package.json"
---

# The extension uses only VS Code's public API, up to VS Code 1.105

Facade Extension runs in VS Code and in the editors built on it, from VS Code 1.105 on. An internal command, a
proposed API or an API newer than 1.105 works in the developer's editor and then fails, or stops the extension from
loading, in an older editor or another VS Code-based editor. No test checks this: DEV-1 and DEV-3 in
[Extension engineering](../../docs/extension/islands/engineering.md) are kept by review.

## What breaks the requirement

- Declaring `enabledApiProposals` in either manifest, or calling a proposed API (DEV-1).
- Running an internal or underscore-prefixed command through `vscode.commands.executeCommand`, or a workbench command
  a person cannot bind to a key (DEV-1).
- Reaching into VS Code's internals, such as reading a private property of a Quick Pick, a terminal or a webview with
  `Reflect.get` or a cast. The only allowed internal is the Quick Pick's `update`, for `hideCheckAll` and
  `alwaysVisible` in Filter Agents and New Agent's Location step, and the code must still work when `update` is
  missing or throws (DEV-2).
- Using an API, an option or a manifest contribution that VS Code 1.105 does not have (DEV-3).
- Setting `engines.vscode` in `extension/vscode/package.json` or `extension/vscode/window/package.json` to anything
  other than `^1.105.0`, higher or lower, or pinning `@types/vscode` in `extension/vscode/package.json` to anything
  other than exactly `1.105.0`, such as another version or a range (DEV-3). A lower range advertises editors the
  extension is not checked against, and other types no longer prove that the code compiles against 1.105.

## What satisfies it

Both manifests declare `engines.vscode` `^1.105.0`, and `@types/vscode` stays pinned to `1.105.0`. The code uses
public `vscode.*` API available in 1.105, the extension's own commands, `setContext`, and documented, bindable
workbench commands such as `workbench.action.reloadWindow`, `workbench.action.openSettings2` or
`workbench.action.pinEditor`.

## Examples

Correct, `extension/vscode/src/ui/pickers/location.ts`: the internal `update` is optional and guarded.

```ts
const update: unknown = Reflect.get(picker, 'update');
if (typeof update !== 'function') {
	return false;
}
```

Incorrect: a command that is internal and not bindable.

```ts
await vscode.commands.executeCommand('_workbench.openWith', uri, viewType);
```

Incorrect: a property VS Code does not publish.

```ts
(terminal as any)._instance.focus();
```

When reporting, name the API or command, why it is internal, proposed or newer than 1.105, and the public
alternative if there is one.
