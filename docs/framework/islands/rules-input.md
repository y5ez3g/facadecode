# Rules: input

## Guide

The input child of [rules](rules.md) reads a CLI's input box from its screen. It tells whether the box is usable,
holds a draft, is unknown or shows a menu or question of the CLI's own; it tells a pasted message's own draft from
anything else in the box; and it judges what a probe's Space and Backspace did. The daemon's typist and readiness
decide when to type from these readings; the input child only reads. This page was split from the rules page because
of its size; the layer, the other children and the rule-file format are on [rules](rules.md).

```mermaid
flowchart LR
    V["ScreenView or Screen<br/>from the agent's screen"] --> R["input readers<br/>read_box, read_draft, ..."]
    IR["the rule's input and paste sections"] --> R
    R -->|BoxReading, InputInfo| A["daemon: agent actor"]
    A --> T["typist: paste, submit"]
    A --> Y["readiness: tool startup"]
    T -->|probe rows| P["probe: space_taken, verdict_of, restored"]
```

- **Owns** no state: it reads the `input` and `paste` sections of a CLI's rule and a screen view the caller gives it.
- **Boundaries:** it never decides when to type, writes terminal input, reads CLI reports, hooks or session files, or
  keeps state between readings.
- **Talks to:** the daemon's agent actor, typist and readiness, through the functions re-exported from
  `facade_rules`; it reads [screen](screen.md)'s `ScreenView` and paint evidence.

## Reference

### input

Reads a CLI's input box from its screen, tells a pasted message's own draft from anything else in it, and says what a probe's space and Backspace did to the box (`input/mod.rs`, `input/paste.rs`, `input/probe.rs`).

- **Owns:** nothing. It reads the `input` and `paste` sections of a CLI's rule, and a screen view the caller gives it.
- **Keeps:**
  - Ordinary readings use the screen's cells, their dim, inverse and colored marks, the cursor,
    and an open synchronized update. For automatic delivery the daemon also supplies whether the
    input is untouched.
  - Each mechanism (`frame`, `prompt`, `editor`, `box`, `prompt_row`) knows only the layout its CLI was recorded drawing. Any other screen reads `unknown`, or `interaction` when one of the rule's menus or questions shows.
  - A row of only rules, blocks, background color or scattered dim or colored dots shows nothing a
    person or the CLI wrote. Every mechanism counts it as blank where it expects a blank row, and
    leaves dots scattered after the cursor on its row out of the box, each at least two blank cells
    from any other glyph (MSG-53). Codex 0.174.0 draws such rules in place of blank rows where its
    terminal's colors are unknown, and such dots while it starts. A rule a person typed into the
    input is still text.
  - A box that misses one of its rules or borders still reads where the cursor places it: a caret that shows, or,
    for a frame rule with `hidden_cursor_in_frame`, the hidden cursor on the prompt row. A blank or decorated row
    stands in the missing rule's place. The rule's menus and questions read first, and an uncertain row is probed as
    in a complete box. Without its lower rule, a box ends at its first blank row, and only the CLI's footer, one
    block of rows, may stand under it; more could be the rest of a draft whose next line is empty. Pi's editor
    without its lower rule reads only when it is empty, Copilot's editor, with its rail or its rules, needs a
    visible cursor, and OpenCode's bar on every row bounds its box, so a blank row may stand where a border is
    missing (MSG-53).
  - Menu patterns match logical lines. Terminal-wrapped rows are joined before matching, and
    regular expressions see the lines without trailing ASCII spaces. Patterns for exact text
    can also account for continuation indentation the CLI draws itself. Leading columns,
    adjacency and hint ranges distinguish native menus from composer text. When the reader cannot locate
    the input or a native menu, it checks [the rule's dialog controls and notices](rules.md#dialogs) before returning
    unknown input (MSG-30, MSG-59). A match uses the row of those instructions as its redraw anchor.
    This includes Shell mode, search and question controls. A known draft still takes precedence.
    The list need not repeat a login, approval or question already identified by kind.
  - Claude's theme chooser shows its heading, the `/theme` help and a selected native theme.
    Its Select model menu shows the heading and the footer for using the model in this session,
    saving the choice or cancelling.
    Kiro shows a login question with a selected Yes or No, which also reports an authentication
    wait. Grok Build's `Choose a sign-in method` reads as an interaction with an `auth` wait, and its
    folder trust question, with `Yes, proceed` within ten rows below it, and its tool approval cards
    read as interactions with a permission wait.
    Its AskQuestion form reads as a question wait when a numbered radio-option row and the form's
    `Enter:submit` footer both appear. The form hangs off a band on its left: `┃` in the unified
    build, `│` in the stable build (1.0.104). 40 columns wide, the stable build's footer leaves out
    `· y copy`. The rule takes either band, and the footer with or without `· y copy`.
    A form quoted above an ordinary composer does not override that composer.
    Kiro trust and Devin's `✱` trust question are also interactions. Devin's startup theme choice
    reads as an interaction when its question and confirmation footer are visible.
    Antigravity's Switch Model panel is an interaction when its heading and keyboard footer appear.
    Muse Code's Choose model panel is an interaction while its heading and confirmation footer show.
    Copilot's session model chooser and Oh My Pi's Models chooser match their headings and
    keyboard footers. Oh My Pi's footer can end with an ellipsis in a narrow terminal.
    Pi recognizes an empty model chooser by its no-results message and cancel instructions.
    Its legacy hooks migration waits for a key after the migration warning. Devin's model chooser
    matches its search prompt and confirmation footer.
    Kiro's option menus read as interactions by the footer below their selected `❯` row, so its
    trust-all-tools warning does at any window height. A terminal too narrow for the footer
    `esc to cancel · ↑↓ to navigate · ↵ to select` wraps it, as Kiro 3.8.2 does 40 columns wide,
    so its first line counts cut after any of its words from `cancel` on (MSG-53).
    When the workspace trust heading scrolls away, the selected workspace choice and the nearby
    `esc to exit` footer identify the question.
  - Frame, editor and prompt rules use a `scrolled` object that identifies the scroll layout by `position`.
    For `rows` (Muse Code and Antigravity), one capture in each pattern counts the hidden rows
    from separate marker rows inside the frame. For `scrollbar` (Grok Build), the frame's right side
    holds a scrollbar: its `thumb` glyphs stand `inset` columns left of the side, and the rows of the
    bar above and below the thumb stand for the draft out of sight there, counting rows of the bar,
    not of the draft. For `rules` (Claude Code and Pi), the patterns
    capture counts from the upper and lower border rules. A frame with a marked upper rule can
    start on a continuation row. A mark without a number counts as one: Pi draws its status on the
    upper rule, before the count, and leaves the count out where both do not fit.
  - Where the screen has no room for Pi's whole `editor`, as queued messages take it or the window is
    small, Pi cuts the editor short: it keeps the cursor's row and leaves out the lower rule first,
    then the upper rule and the rows under it. The reader then takes the rows up to the cursor that
    are the editor's however much was cut (`least_rows`, a rule among them included) as a draft, and
    nothing as empty. The cursor has to be Pi's own, behind the text, over Pi's footer, the lower
    rule or the screen's end, and no menu shows. Without the upper rule among those rows, rows may
    be out of sight above: `InputLine::cut` says so, and `BoxReading::draft_hidden` counts one row
    there for telling a message's own draft. `hidden` stays empty, as Pi marks nothing.
  - Pi asks some questions with an editor of its own, between two rules like its input's. Such an
    editor is an interaction, never an input. `question` describes the row of `keys` that stands under
    it. Where the keys are out of sight, the rule over the question (`top`), a blank row, the question
    and a blank row over the editor tell it: an interaction where the footer's `footer_rows` are cut
    as well, as Pi cuts its footer first, and unknown over a whole footer, never usable. Over a whole
    footer, an extension's rows or a footer of more rows may have taken the keys' place, and Pi's own
    input can stand under such rows too.
    The question fallback, and the editor's upper rule, skip a rule that closes a notice in the
    transcript: `transcript_notice` matches the rows from the previous rule or the viewport's first
    row. Pi recognizes its `Package Updates Available` notice by its `Packages:` list under any of
    the notice's rows, with or without its title, or by the list's last items alone once the rows
    over them have scrolled out of view, as its closing rule can still stand above a reply (TERM-56,
    MSG-29, MSG-53). A rule on the viewport's first row may close something out of view: over a cut
    footer the fallback reads it as unknown, and over a whole footer as no question's rule, as a
    question that reaches the first row has had its footer cut. Rows that a notice or a rule adds
    between the question and the editor are passed over.
  - Muse Code's frame also scrolls without a mark (`scrolls_unmarked`), its prompt row with the
    draft's first rows. A frame without its prompt row is then a draft cut above, as Pi's cut editor
    is, where it ends in the cursor's row, behind the text, and no menu shows. A frame rule's
    `suggestion` describes a row of the CLI's suggestions for what is typed, after the input's
    margin, as Muse Code's `/usage  Show session usage`; the draft ends above the rows under the
    cursor's row that match it down to the lower rule (MSG-56). The pattern tells those rows, not
    their color: Muse Code 1.4.25 colors a slash command the person typed as it colors its
    suggestions, so color alone could take typed text for one.
  - Frames can specify an indent and a second prompt glyph. Kiro anchors its prompt rows at the
    cursor and reads wrapped rows using that prompt's margin.
  - Grok Build draws its input in a rounded box with a `❯` prompt in its unified build, and in a
    square box with a `>` prompt in its stable build (1.0.97); its `upper`, `lower` and
    `alternate_prompt` take both; the stable build's approval card, a `│` band with `>` before the
    action over the `N/N:select` hint, waits for permission like the unified build's `┃ › Allow`
    card. The stable build keeps keys typed while it starts its session, so its box is usable as
    soon as it is drawn. The lower rule ends with a label and one dash, such as
    `Grok 4.5 (high) · always-approve ─╯`; where the box is too narrow, 1.0.104 cuts the label and
    ends it with `…` right before that dash, so `lower` takes a label followed by a space or by `…`,
    down to the `…` alone (MSG-53). Each has a side glyph at each end of every row between the
    rules. The frame rule's `sides` names them, `left` in the column where the upper rule starts
    and `right` in the one where it ends, and the reader blanks them on every row down to the lower
    rule before it reads the frame; the right end is found from the back of the row. Its
    `waiting_above` matches the `Starting session…` spinner row above the box, which blank or
    decorated rows or a notice may part from the box: while it shows, an empty or uncertain input
    reads `unknown`, as Qoder's does.
  - Copilot's complete editor can show `Working`, `Executing` or `Running`. Its native pulse rotates
    through ●, ◉, ◎ and ○. The footer requires `ctrl+c interrupt`. Before that hint Copilot can
    draw an integer byte count with or without `B`, a size with a binary unit, or no count. It can
    leave extra spaces before the interrupt hint. Its `live_notice`, `Please use /login to sign in to
    use Copilot`, reads as an `auth` wait wherever it stands above the editor's upper rule, on one
    whole row or wrapped at word breaks over the rows right above.
  - Kiro's initialization hint keeps automatic input unavailable. Its colored Working and ready
    hints use the reversible space probe to distinguish a usable composer from a draft. A fresh
    drawing of the native Working hint after Enter can confirm that the CLI cleared the submitted
    draft, even as the elapsed time in the hint changes.
  - Devin uses `❭` inside its two-rule frame. Qoder sets `hidden_cursor_in_frame` and can use
    the hidden terminal cursor without an inverse cell when its position is inside the complete
    input frame, or on the prompt row of a frame that misses one of its rules, at or after the
    input column. Both colored hints still need the reversible
    space probe to distinguish them from a draft.
    Claude Code uses the same check when losing focus removes its inverted cell.
    Claude's upper rule can carry a history label after three dashes or a session or custom agent
    name before the single dash at the right edge. The prompt and lower rule still identify the
    complete frame.
    Its hardware cursor stays hidden and moves with the input caret. With `menus_overlay_frame`,
    a recognized menu takes precedence over a frame behind it while the cursor remains hidden.
  - Qoder's terminal setup reads as an interaction for either selected choice when the
    `↑↓ navigate · Enter select` footer follows within three rows.
  - A frame rule's `waiting_above` names the CLI's mark that it is still preparing its input, then
    the CLI's own rows that stand between the mark and the upper rule. The mark fills a whole row;
    blank and decorated rows and a notice of up to two rows may stand among the rows under it, and a
    mark further up belongs to the transcript. Qoder's names its resume spinner, then its divider and
    mode strip. While they show, an empty or uncertain input reads `unknown` without a Space probe.
    A recognized draft still reads `draft`.
  - Kiro sets `drawn_cursor` on its prompt-row rule. While the terminal cursor is
    hidden, a single inverse cell at or after the input start of a prompt row or one of its
    wrapped rows supplies the cursor position for the input reading and the space probe. With zero
    or several such cells, the rule checks for a menu. A visible terminal cursor supplies its own
    position. Kiro's drawn cursor appears inside the synchronized composer update. The hidden
    terminal cursor moves after the update closes.
    For an input row that may hold a hint or draft, the redraw check covers every drawn cell
    on the input row, including the prompt itself. A framed input must still have both borders.
  - Oh My Pi's default Band has a colored status row above its `╰─ ` prompt. With a visible
    terminal cursor in that input, the colored three-column margin bounds the draft, including
    blank continuation rows. Box frames its input beneath a status row in the top border.
    Borderless, Rule, Claude, Rail and Field show their status under the editor. Each layout
    separates the editor's gutter and border from draft text. The editor rule's `composer` names
    their glyphs. For Box: `framed_status`, the upper border; `frame.side`, which starts each row
    over the last, and `frame.edges`, which may end them in the last column; and `frame.corner`,
    which ends the last row, whose start is the band's `prompt`. For the rest: the `footer`; the
    `rule` glyph, a row of which, like a blank row, may close the editor over the footer, and one of
    which may stand before Box's corner; `sides`, a `left` glyph in the first column of every row and
    any `edges` that end each row, for Rail and Field; else the `prompt` (`❯ `) that starts the first
    row, with as many blank columns under it. The text starts after the band's prompt in Box and
    after the composer's prompt in the rest. A composer needs the band; each glyph is one cell, and
    the prompt is visible and ends in a space. The right-aligned thinking shortcut
    is part of the editor chrome when the cursor is at the start of an empty row.
    Oh My Pi's Pi layout uses two horizontal rules. Band holds one
    more input row than Pi at the same terminal height. A full `unmarked` viewport reads
    `unknown` and can provide the visible end of a paste for verification. The daemon uses
    this evidence only when it started the paste in an empty input box in the same input generation.
    The first-run setup wizard reads `interaction` from the complete default
    `↑/↓ select · ⏎ confirm · ⎋ skip · ⌃C exit setup` footer at the bottom when the scene fits.
    A readable editor takes priority, and a clipped or remapped footer supplies no match.
    Oh My Pi draws what it predicts the person types next from the cursor on, in another color than
    the text before it. The reading leaves that out of the draft, and so does Copilot's rail reading
    for its hint of a command's arguments, such as `[print]`; text drawn dim after text that is not
    counts as another color. Copilot can also draw that hint in the typed text's own style, so its rail
    rule's `argument_hint` describes the command before the cursor and the hint after it, on the draft's
    first row (MSG-56).
  - Copilot draws a colored rail or two plain full-width rules around its input. Both layouts
    require the hardware caret position and a recognized Interactive, Plan, Autopilot, or working
    footer below the editor. After the mode comes ` · ` and the whole permission (`Manual Approval`,
    `Assisted Permissions` or `Allow All`), or, where a narrow terminal leaves no room for the
    permission beside the model's name, two or more spaces and that name (MSG-53). Where a segment
    of that footer, between ` · `, is one of the rail's `other_modes` (`Shell`,
    `Autopilot (limited)`, `esc exit shell mode`), the editor takes no
    message and reads as no input box. Each mode is visible text without edge whitespace or ` · `. Copilot parks the caret when it hides it on focus loss.
    `hidden_cursor_in_rail` can use that position inside the complete editor after checking for a
    menu. Copilot can clear the editor and switch to a working footer in the same drawing.
    An empty row with the caret at its start shows the composer is clear. Visible text can
    indicate that the draft returned.
    The plain frame additionally has a `❯ ` prompt. A full viewport uses the shared editor
    guard. Its compact `[Paste #N - M lines]` marker supplies the paste's line count.
    The full bold sign-in notice, with or without color, two rows above a recognized editor reads `interaction`
    with the `auth` wait kind.
    The same styled notice, on one or more rows, also matches directly above one to three
    indented project rows ending in the native `Run on:` context.
    Manual `/login` stays available, and Copilot continues to report its state through OSC.
    The screen reader confirmation shows the current choice, another answer, and the navigation footer.
  - Pi draws startup tool download notices above its editor before the submit handler is ready.
    The editor reads `unknown` while a styled download notice is newer than that tool's
    installation or failure notice. Where the screen shows no dim text at all, its dim text came out
    plain, so a plain download notice counts too. Pi keeps those notices in the transcript after startup.
  - Codex's `prompt` input accepts `›` and its `alternate_prompt`, `»` at Ultra effort.
    The updater menu reads `interaction` when the selected `Update now` row has the
    `enter continue · esc skip` footer within five rows. This also covers the wrapped option
    in the 120-column recording. The extra-thought menu matches its complete
    `Giving this request a little extra thought` title and `Dismiss and keep waiting` option
    across both terminal wrapping and continuation rows.
    The model line is the footer row where ` · ` leads from the model to the folder. In a narrow
    window Codex wraps the footer, and that row can end right at the dot, after a drive letter or
    after the letter's colon. `wrapped_model_line` takes such a row only with the next row going on
    with the folder: a drive, `~` or `/` after the dot, the backslash after the colon, or the colon
    and backslash after the letter. Text that only ends in a dot or a letter is no model line.
    Codex can instead cut the folder with `…`, which `model_line` takes right after the dot, the
    drive letter or the letter's colon.
    A wrapped footer can end with a shortcuts row that may include aligned status, the
    `tab to queue message` hint, or a standalone warning count ending in `f2 to view` with at least
    20 leading spaces. When a draft hides the hint, a colored model label identifies the
    wrapped footer. In both cases the model line must start the contiguous, indented footer
    and have a blank row above it.
    Its `last_column` position uses dim glyphs (`↑` and `↓`) in the last column of the first
    and last input rows. When the model line is absent, those glyphs anchor the scrolled composer.
    The draft omits the glyphs and the reading reports one hidden row for each marked side.
  - OpenCode's box has one space between the bar and the text below `narrow_below` (44 columns),
    and two spaces from that width. Its `interaction_footer` matches the native Shell label on
    the last row of the active box. An empty Shell box or one with a draft reads `interaction`
    and waits for the person. Where the screen ends within the box, its rows up to the cursor
    are a draft, and nothing as empty. The cursor has to be behind the text, over a blank row of the
    box or the screen's end, and no menu shows.
  - In a narrow window, Muse Code ends the title in its frame's upper rule with `…`, and Codex draws
    `…` in its model line in place of the folder.
  - Where a draft does not fit with Codex's model line, Codex leaves the model line out and marks
    nothing. Its input from the prompt row down to the cursor's row is then a draft, never an empty
    input: the cursor stands behind the text of the input's last row, the rows under it are blank but
    for the screen's last, where Codex keeps its status, and no menu shows.
  - An open synchronized update reads `unknown`. A reader using the terminal cursor's position
    returns `unknown` when that position is off screen. While that cursor is hidden, readers
    require an inverse cell at its position unless the rule identifies a drawn caret or permits
    a hidden caret in a frame: in a complete one, or on the prompt row of one that misses a rule.
  - Colored text alone where the input starts could be a hint or a draft. Claude can also draw hints without styling. For automatic delivery to a fresh input that has received no external edits, the reader marks a single unstyled row at the input start as `unknown` and unsure. Ordinary input reads identify that writing as a draft. A dim hint or a mode placeholder shown above its footer counts as empty while the cursor is where the input starts.
    A frame rule's `dim_cursor_hint` gives the full text of a single-row hint with its first glyph inverted by the cursor and its remaining glyphs dim.
    A frame or prompt-row rule's `submission_hint` matches a colored hint in a fresh, complete composer after the submission key. The typist uses the hint to confirm that submission.
    A prompt-row rule with `plain_hints` (Kiro), which requires `drawn_cursor` and a `submission_hint`, also takes its placeholder, unready hint and submission hint in the default color, which Kiro 3.6.2 draws when no terminal answered its background query. The text must follow the blank drawn caret; it then reads as a colored hint does. Kiro's collapsed-paste cue is told by its caret after the marker, not by its color.
    A frame rule's `notice` gives text that ends the row under the lower rule, or the row above the upper rule, while the CLI waits for the person, such as Claude's `Not logged in · run /login`; the input then reads `interaction` with the notice's wait kind.
    Where a `box` has its half-block border, text past the border's last block and parted from the box by a blank column belongs to OpenCode's sidebar and is not read as input.
  - A probe is judged from two readings, before its key and after: whether its space went in by the cursor and the text, what the row was by the text alone, and whether Backspace put the box back by every cell and the cursor. The judgment does not use the time between the readings; the daemon reads the input every 100 ms until it is drawn still, for up to 2 s after the key (`framework/crates/daemon/src/agent/typist/probe.rs` `PROBE_READ`, `PROBE_STILL`).
  - The evidence names the rows, never the draft's text. The draft's text leaves `read_draft` only as its second value and is never saved.
  - The shape check compares the full text or the CLI's placeholder for a paste of that size.
    Literal comparisons match canonically equivalent Unicode text, including a cell whose base
    character carries combining marks. Whitespace is ignored because wrapping and indentation
    draw it differently. A draft scrolled out above only has to show the text's end. The typist
    uses the shape alongside its evidence of draft ownership.
  - `paste.bracketed` says the CLI enables bracketed paste on all screens where Facade can deliver a message.
  - `paste.backspace_unit` records how the editor deletes literal text. It accepts `grapheme`,
    `legacy_grapheme` and `code_point`. `paste.backspace_single_code_points` records any characters
    the editor deletes individually at the end. They say what one Backspace leaves, for a person's
    keys and for the line break an Enter added.
  - Kiro's `tab_to_expand` cue matches the colored single-row disclosure at its native caret.
    It offers Tab to reveal a paste. The resulting draft must show the full text for
    confirmation, with the usual whitespace handling. If the prompt scrolls above the viewport,
    the reader can follow the complete draft from the disclosure's original row to its live cursor.
  - OpenCode's `[Pasted ~N lines]` counts the lines after trimming whitespace from both ends of the paste.
    Grok Build's `[Pasted: N lines]` counts the lines once CRLF, a lone CR, U+2028 and U+2029 are
    line feeds: a last line feed starts no new line, and empty lines before it still count. Its
    `[Pasted: N KB]` counts the UTF-8 bytes after the same change, in whole thousands.
    Claude Code's `[Pasted text #N]` matches a paste with no line break.
    Antigravity's `[Pasted text #N M chars]` counts Unicode scalar values, including line breaks.
    Muse Code's `[Pasted Content N chars]` counts Unicode scalar values after expanding each tab to
    four spaces.
  - Codex's and Muse Code's `[Pasted Content N chars]` can also stand among text they show as typed,
    as `amid_text` says: without bracketed paste they fold each run of keys they take at once and
    show the rest as typed, such as a first character taken alone, or the start of a message whose
    typing paused. The draft is the message's own when its typed parts are the message's text in
    order and each placeholder's number counts exactly the characters of the part it stands for,
    from where the typed text before it ends or after whitespace the draft leaves out (MSG-34).
    A part can end between an emoji and its U+FE0F, which then shows nowhere, so the one right
    after a counted part need not show.
  - Antigravity's mode placeholders include
    `Auto mode: edits & safe commands auto-approved (shift+tab to cycle)`.
- **Never does:** decide when to type, write terminal input, read CLI reports, hooks or session files, or keep state between readings.
- **Interface** (re-exported from `facade_rules`):
  - `read_box(&InputRule, &ScreenView) -> BoxReading` gives the reading, the draft's text,
    its cursor within the draft rows when located, the input's first row, any recognized wait kind, and whether the
    reading is unsure. `BoxReading::logical_draft(paste)` joins display wraps and maps the caret
    to an offset in the logical text, including when the cells and paste have equivalent Unicode
    spellings. Final spaces or tabs in the paste are presentation padding for this comparison.
    A caret on a blank soft continuation can be in that padding.
    The `InputLine` includes the
    input's starting column and cursor, its cells and styling, and whether the box has more rows.
    `BoxReading::draft_hidden() -> Option<HiddenRows>` gives the draft's rows out of sight for
    telling a message's own draft: the marked ones of `info.hidden`, or one row above where the
    screen cut the input without a mark (`InputLine::cut`).
    `BoxReading::is_unread() -> bool` reports an `Unknown` reading with no first row, as in the
    middle of a frame. An unsure reading has its first row, which a probe compares.
    `BoxReading::cursor_inferred` is set when the reader placed the input from a complete box while
    its caret was absent; the daemon's typist checks it before it relies on the caret.
    `moved_input(rule, before, after) -> Option<InputLine>` gives `before` where the complete frame
    `after` draws the same input on another row, or on its own row again: the same start, the caret
    at the same place and the same text, or a hint the rule knows in both, as Kiro's working hint.
    The daemon's probe uses it to follow an input that moved.
    A full unmarked editor viewport may also return `paste_tail`, the displayed text ending at
    its caret. It retains the unknown input state. The daemon can use the tail only to verify
    an active paste that began in an observed empty box. The tail ends at the cursor, or includes
    its character where the cursor stays in the screen's last column of a full last row;
    `tail_fills_row` marks the second.
    `BoxReading::new(info, draft)` builds a reading without the geometry or paste evidence.
    `frame_writes` uses Screen's cell-write evidence at the input caret it located, including a
    caret that the CLI drew away from the terminal cursor.
  - `read_box_for_typing(&InputRule, &ScreenView, bool) -> BoxReading` considers an unstyled
    row ambiguous when the daemon reports untouched input and the CLI's rule allows a probe.
    Inspection reports the ambiguity, and delivery can probe the row.
  - `read_box_with_redraw(&InputRule, &Screen, bool) -> (BoxReading, bool)` adds whether the
    recognized input was drawn after the caller's input boundary. Its input flag has the same
    meaning as in `read_box_for_typing`. The returned flag covers the menu anchor in an interaction
    and both borders, the prompt and visible text in a complete ordinary frame.
    The actor supplies complete frames in output order.
  - A menu can supply a `wait_kind` with its input interaction. Sign-in menus identify the wait
    as `auth` without reading what the person types into them. Codex browser sign-in uses the
    cancellation footer anywhere below its title on the visible screen because the link can
    wrap across many rows.
  - `read_draft(&InputRule, &ScreenView) -> (InputInfo, Option<String>)` gives the input state,
    evidence, mechanism and scrolled rows along with the draft's text. `read_input` gives
    `InputInfo` alone. The actor uses ordinary readings for readiness, state and
    tracking when the CLI takes a person's draft.
  - `with_paste_text(&PasteRule, draft, pastes) -> String`: the agent actor uses it to give back the
    pasted text behind the placeholders in a draft the person submits. A paste of only whitespace,
    or one the draft shows as itself outside every placeholder a paste fits, as rows draw it
    (wrapped, and without whitespace at a row's end), is behind none. Where the draft shows as many
    placeholders as there are pastes that fit them, apart from each other, and each of those pastes
    fits the one in its turn, the pastes take them in the order they came. Otherwise pastes that fit
    the same placeholders, which no other paste fits, are told apart only by their order, so
    placeholders whose number differs from theirs stay as they are.
  - For the typist:
    - `PasteRule::brackets_delivery() -> bool` selects whether to wrap automatic delivery in paste brackets.
    - `is_own_draft(&PasteRule, draft, text, hidden) -> bool` matches the message in the input box before submission.
    - `is_own_paste_tail(shown, text) -> bool` compares a nonempty viewport tail with the
      same paste's suffix, ignoring layout whitespace.
    - `is_only_paste_end(shown, text) -> bool` is true where no earlier part of the text ends with
      those rows; the daemon asks it of a tail that `tail_fills_row` marks.
    - `shows_folded_end(&PasteRule, draft, text, hidden) -> bool` reads a scrolled draft backwards,
      typed text and `amid_text` placeholders alike, and is true where it is the text up to its end
      and up to no earlier point of it. A marker that the top edge cut is passed over.
    - `Pasted { text, windows }` is a paste for `is_own_draft`, `is_own_recovered_draft`,
      `shows_paste_placeholder`, `shows_folded_end` and `shows_counted_placeholder`; a `&str` is
      one on a screen no Windows console draws. With `windows`, in a scrolled draft the blank rows
      above a placeholder rule out the earlier points that lack them (MSG-34).
    - `is_own_recovered_draft(&PasteRule, draft, text, hidden) -> bool` also recognizes historical
      layouts declared by `paste.legacy_split_prefixes`. The rule verifies the visible typed prefix
      and the placeholder for the remaining paste.
    - `PasteRule::shows_tab_to_expand(&BoxReading) -> bool` recognizes the native disclosure.
    - `is_full_draft(draft, text, hidden) -> bool` compares the fully revealed draft with the
      paste, allowing layout whitespace differences.
    - `settle_time(&PasteRule, text) -> Duration` gives the base wait plus the wait for each line.
    - `console_typing(&Rule)` adds a pre-submission wait for Windows CLIs that read native console records.
      The extra time is 3 ms per UTF-16 code unit for Codex and Grok Build and 1 ms for Muse Code.
      macOS and Linux use the CLI's ordinary settle time. Windows sends line breaks as Shift+Enter for
      Codex and Muse Code and Alt+Enter for Grok Build, because a pasted return can submit a partial draft
      when native keys arrive far apart. For automatic delivery, these console rules and OpenCode's
      Windows paste rule require evidence that the end of the draft has appeared.
      [Console rule conversion](../../../framework/crates/rules/src/lib.rs) · [Daemon typist](../../../framework/crates/daemon/src/agent/typist/mod.rs) · [Delivery rules](../spec/messaging.md#per-cli)
    - `key_records_typing(&Rule)` types the whole paste, brackets and line breaks too, as key-down records on
      Windows, where the rule sets `paste.key_records_on_windows`, and adds no wait; keys go as before. Oh My Pi's
      rule sets it: Oh My Pi turns on win32-input-mode itself and keeps a paste's content as it arrives (MSG-33).
    - `PasteRule::submit_clear_time() -> Option<Duration>` gives the hold limit once the submission key
      reaches the terminal. Where measured, `submit_clear_ms` uses the larger of the idle and working
      p99.9 times from key write to complete empty input under load, rounded up to a millisecond.
      Grok Build's configured 1000 ms gives a margin over its slowest macOS clear of 73.6 ms.
    - `PasteRule::retry_submit_time() -> Option<Duration>` gives the wait before checking a retained
      draft for another submission. Enable it where a submission key on an empty input is harmless.
      Built-in rules that configure both timings use the same interval for both. Qoder and Grok Build
      settle for 80 ms before their first Enter.
    - `PasteRule::trusts_undrawn_input() -> bool` (`paste.retry_undrawn`) lets a retry use the last
      unchanged draft when the typist can prove ownership. Grok Build's retry interval enables that
      retry. Retries still require an unedited draft and permission to write (MSG-36).
    - `is_same_draft(draft, seen, text, hidden) -> bool` compares the observed drafts, including the placeholder's paste number.
    - `is_paste_placeholder(&PasteRule, draft)` identifies a configured paste marker that stands alone,
      or right after a first character the CLI typed alone. A placeholder among more text could be
      text the message holds, so only `shows_paste_placeholder(&PasteRule, draft, text)`, which
      additionally checks each size against the paste, tells it.
      The typist uses its observed marker to retain the paste's identity.
    - `shows_paste_end(&BoxReading, text)` identifies the logical end for incremental input.
      `read_box_for_screen` attaches evidence from cells painted since the paste began. Each
      row of the draft that holds glyphs needs one of them painted since then, and the last
      glyph needs paint too. ConPTY prints only the cells a frame changes, so the other glyphs
      and blanks need no paint of their own, a blank row with text under it included; a blank row
      under the text needs a line feed or paint at its first column (MSG-34). Soft wraps join one
      logical line. Painted
      horizontal blanks, including Unicode spaces, and line feeds can prove the tail after the
      last glyph. The reader compares canonical text using the draft summary's logical layout
      rules. A unique visible suffix and its painted tail can locate the original last glyph
      with the start of the draft scrolled out.
      The blank count starts after the actual final grapheme, including a retained zero-width one.
      The caller establishes ownership of the box.
    - `BoxReading::shows_full_row_end(&PasteRule, text)` identifies the end of a paste that filled the last row
      of its draft, where a `prompt` or `frame` rule sets `wrap_margin`: the columns the input
      leaves free before its right edge, which is the screen's edge or the frame's right side. The
      CLI then draws the caret on the blank row underneath itself, with no terminal wrap or line
      feed, which otherwise reads as a line break. The spaces that end the paste must take at least
      the last row's room, and the caret may be no further along the next row than they went past
      it, as Grok Build leaves out a space that did not fit. The draft must show the paste to its
      end, as its typed text or as `shows_paste_placeholder` or `shows_folded_end` tell it, which a
      paste that ends in a line break never does (MSG-34). Codex and Grok Build set it; Muse Code
      keeps its caret on the full row and needs nothing.
    - `BoxReading::shows_literal_paste(&PasteRule, text)` checks the entire visible prompt draft
      against the literal paste in a complete frame. Its cells through the real terminal caret
      must be unstyled. The caret's position includes the paste's final ASCII spaces. The typist
      uses this evidence for live Windows console submission (MSG-34).
    - `BoxReading::shows_counted_placeholder(&PasteRule, text)` checks a complete frame whose
      draft shows the whole paste as the CLI's placeholders, alone or among typed text. Each typed
      character must be the paste's next one that is not whitespace, and each placeholder's
      number must count the characters of its run one by one. Every row must be in view, and the
      real caret must stand right after the draft. A message whose own text reads as a
      placeholder never passes. The typist uses this evidence for live Windows console
      submission (MSG-34).
    - `shows_whole(draft, text, hidden) -> bool`: a draft shows all of a message, alone or among other text. A placeholder or a scrolled draft does not.
  - For the typist's probe, each from the row before its key and the reading after:
    - `space_taken(&InputLine, &BoxReading) -> bool`: whether its space went in: the cursor one column on, the row its space ahead of the text it held, or its space alone.
    - `verdict_of(&InputLine, &BoxReading) -> ProbeVerdict`: the row gone, a `Hint`; moved on by the space, a `Draft`; else `Other`.
    - `restored(ProbeVerdict, &InputLine, &BoxReading) -> bool`: whether Backspace put the box back: a hint's box empty or showing a hint where the input starts, else the row and the cursor as they were.
    - `shape_of(Option<&InputLine>) -> String`: the row's shape for a log, never its text.

### Change guide

- **Files.** `framework/crates/rules/src/input/mod.rs`, `input/paste.rs`, `input/probe.rs`, and the `input` and
  `paste` sections of `framework/rules/<cli>.json`, which `lib.rs` checks as it reads them.
- **Tests.** `cargo test --locked -p facade-rules --test input --test input_variants` from `framework/`, with the
  CLI's recorded screens. `input_variants` reads every recorded screen again under each variation of its look
  (MSG-53); a new screen joins it by being recorded. A reader change for a real CLI needs that CLI's real-terminal
  acceptance as [acceptance](../quality/acceptance.md) describes, at the width where the screen was seen.
- **Docs.** This page; the [messaging spec](../spec/messaging.md) when what a sender sees changes.

### Pitfalls

See the "A screen the rule had not seen" and "A hint the gate cannot see redrawn" entries on [rules](rules.md#pitfalls)
and each CLI's records in the [change register](../changes/README.md).
