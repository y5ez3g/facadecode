# Vendored crates

## ConPTY 1.25.260303002

Microsoft's [Microsoft.Windows.Console.ConPTY 1.25.260303002-preview NuGet package](https://www.nuget.org/packages/Microsoft.Windows.Console.ConPTY/1.25.260303002-preview),
from [Windows Terminal](https://github.com/microsoft/terminal), under the MIT license. The x64 and arm64 runtime files
are unchanged in `conpty/1.25.260303002/win-x64/` and `conpty/1.25.260303002/win-arm64/`, respectively:

- `conpty.dll`, from the package's `runtimes/win-x64/native/conpty.dll` or `runtimes/win-arm64/native/conpty.dll`;
- `OpenConsole.exe`, from `build/native/runtimes/x64/OpenConsole.exe` or `build/native/runtimes/arm64/OpenConsole.exe`.

The package declares MIT through its license expression and link; it contains no separate license file.
`conpty/1.25.260303002/LICENSE` contains the upstream project's MIT license and Microsoft copyright notice; it covers
both folders.

The keeper's `build.rs` selects `win-x64` for Windows `x86_64` targets and `win-arm64` for Windows `aarch64`
targets, and rejects other Windows architectures. It copies both files into `<target dir>[/<triple>]/<profile>/conpty/`,
including when the build uses `--target` or a custom target directory. Installation copies that folder into the
running build's folder. The keeper loads only that build's DLL and keeps the console's signal pipe so either service
can hold the terminal alive. The packaged console host also supplies `ReleasePseudoConsole` on every supported
Windows version.

To update: take the four files, two for each architecture, from the new NuGet release, keep its MIT license, update
the vendor folder and keeper build path together, then run the scenario tests, including the tests where the keeper
ends while agents run.

## alacritty_terminal 0.26.0

The crates.io release (upstream commit `94e7c8874e526b1e67b349d9ba30ddf81669119e`, see `.cargo_vcs_info.json`), used through
`[patch.crates-io]` in `framework/Cargo.toml`. It is a workspace member so that `cargo test -p alacritty_terminal` runs its own
tests with Facade's. `vendor/rustfmt.toml` keeps its upstream formatting.

Facade changes it so that each agent's screen stays within its memory bound (`docs/framework/islands/screen.md`).
Each source patch is marked with a `Facade` comment.

| File | Change | Why |
|---|---|---|
| `src/grid/storage.rs` | `MAX_CACHE_SIZE` 1,000 → 32 | A grid reserved 1,000 rows, about 2.9 MB at 120 columns, as soon as its history grew by one row, which a CLI's first screen clear does. 100 idle agents cost the daemon about 300 MB for nothing. Facade keeps a short history in each grid, so a small reserve is enough. |
| `src/grid/mod.rs` | `HistoryKeeper`, `KeeperSlot`, `Grid::set_history_keeper`; calls in `scroll_up` and `clear_history` | The grid tells Facade of every row its full history is about to drop, oldest first, and of every clear, so that `facade-screen` keeps the older rows compact, exactly. A cloned grid has no keeper. |
| `src/grid/mod.rs` | `Grid::restore_history` | Puts rows back above the oldest history row, raising the history's limit where needed: before a resize, alacritty must hold the rows its reflow depends on, as it would with the whole history. |
| `src/grid/row.rs` | `Row::grow` sets `occ` to the row's length | An upstream bug. The cells `grow` adds are not what the last reset left in the cells after `occ`, so a reused row could keep an earlier background in its old cells after the next reset. Which rows are reused depends on how much history the grid keeps, so a short history and a whole one drifted apart. Upstream, it shows as a stale background on blank cells of new lines after a terminal grew wider. |
| `src/term/mod.rs` | `Term::primary_grid`, `Term::primary_grid_mut` | The grid with the history, also while the alternate screen shows: a resize then still reflows it. |
| `src/term/mod.rs` | `TermDamageState::wrote_cells`, `set_row_writes`, `scroll` and `clear_frame_writes`. `Term::cursor_row_cells_written`, `cursor_row_cells_written_in_scope`, `row_cells_written_in_scope`, `cells_written_in_scope` and `mark_cell_write_boundary` | Cursor movement also causes damage, so damage alone cannot tell `facade-screen` which rows the CLI wrote to or erased. One flag per row tracks writes and erasures since the last damage reset. A second flag tracks them since the last frame or input boundary. Both sets of flags move with the rows as they scroll. Newly exposed rows start with both flags clear. |
| `src/term/mod.rs` | `Config::keep_cleared_screen`, read when the main screen is cleared | Upstream keeps a cleared main screen in the scrollback. `facade-screen` turns this off, so scrolling back shows no page that the CLI took off its screen; the default keeps upstream's behavior. |
| `src/term/mod.rs` | `Term::joins_emoji`, `Term::shows_as_color_emoji`, `Term::widen_emoji`, `Term::keeps_selected_emoji_narrow`, `Term::clear_after_narrow_emoji`, `Term::set_selector_keeps_width`, `is_emoji` and `has_emoji_presentation`, called from `input`'s zero-width branch | A skin tone modifier after an emoji, and an emoji after a zero width joiner, join the emoji's cell like a zero-width character. U+FE0F after a one-column character with an emoji presentation, or a skin tone on a one-column emoji, makes that cell two columns wide. `Term::set_selector_keeps_width` turns the U+FE0F case off, for a CLI that draws such an emoji one column wide, as Codex does on Windows; U+FE0F then clears a character left in the cell after the emoji, where the cursor stays, because such a CLI counts that cell as the emoji's where it redraws; and a flag's two regional indicators share a cell two columns wide (`is_flag_letter`), so that writing over either column takes the whole flag, as such a CLI redraws it. Pi counts these sequences as one emoji two columns wide, as kitty, WezTerm and Ghostty draw them, and draws its own caret; with upstream's widths the caret sat off the terminal cursor, Facade could not read Pi's input box, and the agent stopped taking messages. Rarer sequences keep upstream's widths (`docs/framework/islands/screen.md`). |
| `src/lib.rs` | `#![allow(clippy::question_mark)]` | Clippy 1.98, the pinned toolchain, finds three cases in `tty/unix.rs`, which Facade does not use; upstream lints its own code. |
| `src/lib.rs` | `#![allow(rustdoc::invalid_html_tags, rustdoc::broken_intra_doc_links)]` | Facade documents its workspace with private items and every rustdoc warning as an error; three of upstream's doc comments have an unescaped `Row<T>` or a link rustdoc cannot resolve. |
| `Cargo.toml` | the `ref` test target and `resolver` removed; an `upstream_ref` test target added | The ref tests' recordings (`tests/ref`, 46 MB) are not vendored, and `upstream_ref` runs them from the crates.io package; `resolver` in a member only makes cargo warn. |
| `tests/upstream_ref.rs` | new | Runs upstream's 45 ref tests against the vendored source with every `cargo test`, so that the changes above are checked as upstream checks its own code. |

Not vendored: `tests/ref.rs` and `tests/ref/` (46 MB of recorded sessions) and the crate's `Cargo.lock`. The test
`tests/upstream_ref.rs` takes them from the crates.io package in the cargo registry, fetching it once where it is missing. It
copies the vendored `src/` beside them in `target/tmp/upstream-ref` and runs `cargo test --locked --test ref` there.

To move to a newer alacritty_terminal, vendor the new release the same way, carry over each change marked
`Facade`, name the release in `tests/upstream_ref.rs`, then run `cargo test -p alacritty_terminal`, which runs the ref
tests, and `cargo test -p facade-screen`, whose tests compare a screen that keeps its older rows compact with one that keeps
every row in alacritty.

## vte 0.15.0

The crates.io release (upstream commit `3b3da71c34cc1256c7e20981cf03f8eb95e08ffc`, see `.cargo_vcs_info.json`), the parser of
alacritty_terminal, used through `[patch.crates-io]` in `framework/Cargo.toml`. It is a workspace member so that
`cargo test -p vte` runs its own tests with Facade's. `vendor/rustfmt.toml` keeps its upstream formatting.

Facade changes it so that each agent's screen stays within its memory bound (`docs/framework/islands/screen.md`).
The changes in `src/ansi.rs` have no `Facade` markers. Compare that file with the upstream release to find them.

| File | Change | Why |
|---|---|---|
| `src/ansi.rs` | `SyncBuffer` stores a synchronized update in blocks of 4 KiB to 1 MiB, with a total capacity of 2 MiB | Upstream allocates a 2 MiB buffer for every parser. On Windows, this commits an extra 2 MiB per screen even when no update is in progress. `SyncBuffer` allocates blocks as needed and frees them all when the update ends. |
| `src/ansi.rs` | `find_sync_end` scans each read for the escape sequences that start and end synchronized updates. It also checks up to seven preceding bytes from the buffer. | Upstream searches one contiguous buffer. With separate blocks, the parser must still recognize an eight-byte sequence split across reads. |
| `src/ansi.rs` | `Processor::resume_sync`, `Processor::sync_holds_output` | After applying part of a frame, `facade-screen` can reopen the update to buffer the rest. It can also check whether an open update has buffered output or continues a partial frame. |
| `src/lib.rs` | `#![allow(clippy::useless_borrows_in_formatting)]` | Clippy 1.98, the pinned toolchain, finds one case in `ansi.rs`; upstream lints its own code. |
| `Cargo.toml` | `readme` and the `parselog` example removed | The original vendor omitted both files. |

The upstream `README.md` is included unchanged. The vendor omits `examples/`, `doc/`, `tests/demo.vte`, `rustfmt.toml`
and the crate's `Cargo.lock`.

To update vte, vendor the new release the same way, reapply the changes in the table and run
`cargo test -p vte` and `cargo test -p facade-screen`, whose `memory` tests count what a screen allocates.
