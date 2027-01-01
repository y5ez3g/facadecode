# Architecture

Use ARCH to decide where a change belongs and which dependencies it can introduce. Find the
[island map](#islands) and [crate index](#crate-index) here. Check [engineering](engineering.md) before changing a boundary.

## Rules

### Rules between islands

| ID | Rule |
| --- | --- |
| ARCH-1 | WHEN an operation has effects in more than one island, THE coordinating island MUST determine the order of those effects and give each island it calls only the interface needed for that operation. |
| ARCH-2 | WHEN an island reports to its parent or to another island that uses it, THE reporting island MUST use a return value, a channel supplied by the recipient, a trait implemented by the recipient or a closure supplied by the recipient. |
| ARCH-3 | THE store MUST own all SQL, migrations and transactions on one connection, AND every file and folder in the home MUST have one owner island. |
| ARCH-4 | WHERE the parent island is not one of the five exceptions (the base crate, the kernel crate, the kernel's `interface` and `runtime` modules, and the daemon's `records` module), THE parent island MUST declare its children privately and expose only the items its siblings need, with the narrowest visibility that allows access. THE base crate's `lib.rs` MUST expose its interface through public modules and re-exports from private modules. THE kernel's `lib.rs` and `interface/mod.rs` MUST use `pub mod` to expose the modules other crates need and MUST NOT re-export any items. THE kernel's `runtime/mod.rs` MUST expose only the items the daemon needs. WHEN another crate refers to a kernel item, THE crate MUST use the item's module path. THE daemon's `records/mod.rs` MUST use `pub(crate) mod` to declare `time_limits` and MUST declare every other child module privately. |
| ARCH-5 | WHERE locks nest, THE daemon MUST acquire them in the order listed in `daemon.md`. WHEN an island calls another island it uses, THE calling island MAY hold its own lock during the call if it follows that order. WHEN a function runs under a lock held by another island, THE function MUST NOT wait for a second lock if any code can hold the second lock while waiting for the first. THE keeper and THE relay MUST NOT take locks. |
| ARCH-6 | THE platform and bootstrap modules of base, the keeper and the relay MUST own OS-specific behavior, AND drivers MUST own CLI-specific behavior, AND a driver MUST NOT use another CLI's driver, AND the kernel MUST hold what every CLI shares without naming a CLI. WHERE only one or two built-in CLIs need a behavior, THE drivers of those CLIs MUST carry it out in full. Outside the drivers and base, THE code MUST NOT contain anything used by only one or two built-in CLIs, including questions to the drivers, fields or values in rule files, conditions, facts and helpers. WHERE two drivers need the same code, base MAY hold it as a library. THE owner MUST approve each new question to the drivers and each exception to this rule in advance, AND the change record MUST include the approval. |
| ARCH-7 | WHEN an island's interface fails where a client will see it, THE island MUST return the protocol's `ErrorBody` with a `Reason`. |
| ARCH-8 | THE daemon MUST identify agents and messages by machine ID and number, never by a process ID or a local path. |

- (ARCH-3) Fields are private. Each island of the daemon writes its tables through a table handle. The coordinating
  island decides when to publish a committed result. The [home layout](spec/interfaces/storage.md#home-layout)
  lists the owner of each file and folder.
- (ARCH-5) Only the daemon nests locks.
- (ARCH-6) Choosing how to quote a repair command is a display decision the Shell
  can make (ENG-6). For shared behavior, the driver checks (`framework/crates/drivers/tests/`)
  count built-in CLIs that use each rule field outside `own` or explicitly implement a driver method.
  `SHARED` records exceptions and their approval status.
  Remove a driver's folder and check for dead code and stale exceptions. Even a condition
  that names no CLI can serve just one driver. The tests count fields and methods, so use
  recordings to count the CLIs that actually reach a proposed kernel branch. Include the
  count in the change record. Base holds model-facing text. Records assigns agent numbers
  and Messages assigns message numbers.
- (ARCH-8) A relay's process ID and start time only show that its connection still belongs to the same live relay. A
  session between machines uses the same operations as a local caller, and the protocol carries the origin and the
  target.

#### Examples

| Rule | Passes | Fails | Ask the owner |
| --- | --- | --- | --- |
| For **ARCH-1** | Save the launch and first prompt before listing the agent. Start delivery after publication. | The delivery code also lists the agent. | An order in which a crash can lose a message that Facade Framework has accepted. |
| For **ARCH-2** | The daemon supplies the interface for recording delivery. The typist reports through it. | A lower island calls its coordinator directly. | Not needed. |
| For **ARCH-3** | The bus asks the store for a number. A driver may read its CLI’s own database. | The inbox builds SQL for the store. | A change to a table in the store (ENG-8). |
| For **ARCH-4** | The daemon exposes the time limits its callers need. | The kernel makes an internal module public for a test in the daemon. | Not needed. |
| For **ARCH-5** | Save a Guest rename under the store lock while holding the agent list lock. | A function that holds the lock on an agent's record takes the lock on the agent list. | Not needed. |
| For **ARCH-6** | Use the same input box lookup for every CLI. | In a rejected design, the kernel looked for the input row differently if the cursor was hidden before the message symbol (📨) appeared and visible afterward. Only Qwen Code triggered that branch, even though the code never named it. | Fewer than three CLIs satisfy the condition and their drivers cannot check it. |
| For **ARCH-7** | A failed start returns the protocol error body. | The caller receives error text without a `Reason`. | A new `Reason`, which released clients do not know (ENG-8). |
| For **ARCH-8** | The reference carries the machine and agent IDs. | A notice names an agent by its working folder. | Not needed. |

### Operations that span islands

The coordinating island calls the other islands in a fixed order, so that a replacement daemon can recover or explain an
operation that was interrupted.

| ID | Rule |
| --- | --- |
| ARCH-9 | WHEN an agent starts, THE daemon MUST commit the launch and any first prompt together before it creates the actor, publishes the run and starts prompt delivery. |
| ARCH-11 | WHEN a CLI reports its session, THE daemon MUST commit the report before it sends the session to the agent's actor. |
| ARCH-12 | Retired. See TERM-47. |
| ARCH-13 | Retired. See LIFE-21. |
| ARCH-14 | WHEN a Guest's connection ends, THE daemon MUST remove the Guest's record and inbox together. |
| ARCH-15 | WHEN an agent starts a helper with a first prompt on another machine, THE starter's machine MUST reserve the message number that 0.1.0 and 0.1.1 need for a start result AND the running machine MUST commit the agent and the prompt in one transaction. |
| ARCH-16 | WHEN the run watched by a dedicated Shell Attach exits, THE server MUST allow a short drain for the final screen bytes and exit status, then close the connection and release its watch. |

- (ARCH-9) The daemon assigns the agent's number and the keeper starts the CLI before the commit.
- **ARCH-10** Retired. See MSG-10.
- (ARCH-11) DAPI-17 says when the daemon reads the session's native name or preview.
- (ARCH-14) SEC-26 and SEC-7 cover Guest registration. The daemon identifies the Guest by its relay process. When the
  connection ends, the daemon also ends the Guest's open deliveries.
- (ARCH-15) A repeated start finds the same receipt. If the first prompt fails, its sender gets the notice of any failed
  message, with a number of its own (MSG-23). Only 0.1.0 and 0.1.1 use the reserved number, in their start result. A
  start by a person reserves none, because it has no creator to notify.
- (ARCH-16) Allow up to one second for the final bytes. A shared connection stays open and keeps its other watches.

### Processes and services

| ID | Rule |
| --- | --- |
| ARCH-17 | Retired. See LIFE-36. |
| ARCH-18 | Retired. See LIFE-38. |
| ARCH-19 | WHEN a run is prepared, THE daemon MUST give it launcher paths only, never a build's own program. |
| ARCH-20 | WHEN either service ends, THE other service MUST keep every terminal copy and hand it to the replacement. |

### The definition of the islands

| ID | Rule |
| --- | --- |
| ARCH-21 | `framework/islands.json` MUST be the sole definition of the islands, their responsibilities and boundaries, their permitted dependencies, the names available to each caller and the key terms. WHEN any of these definitions change, THE same commit MUST update the JSON file, the code and the documentation. |

- (ARCH-21) For changes to `framework/islands.json`, follow REL-27.

## Processes

| Process | Program | Lives | Threads |
| --- | --- | --- | --- |
| Command | `facade <command>` | One command | The main thread. The command uses additional worker threads when it attaches to an agent, runs `machine connect` or starts the services. |
| Hook | `facade hook <event>`, run by a CLI | One event | The main thread and a worker that reads standard input within a time limit |
| Keeper | `facade keeper` | While it holds a CLI or a daemon runs (LIFE-40) | One thread waits in a single event loop. |
| Daemon | `facade daemon` | Until it has been idle for 30 seconds (LIFE-39) | See below |
| Relay | `facade-mcp`, run by a CLI or another MCP client | As long as its client keeps its input open | One loop. On Windows, a second thread reads standard input. A worker runs `facade daemon --detach` if no daemon listens. |
| SSH end | `facade machine serve`, run by SSH | One session between machines | One for each direction |
| CLI | `claude`, `codex` and the others | Until it exits or is stopped | The CLI's own |

The daemon uses the same defaults on all platforms (ARCH-6). See
[daemon sizing](quality/performance.md#sizing-a-daemon) for the worker measurements.

- **Workers.** Two Tokio workers run a task for each managed agent, connection, call and watch.
- **Blocking threads.** Up to 64 threads handle writes to the store, screen logs and other files. Each thread exits after
  one second of inactivity.
- **Keeper link.** One thread reads and one writes.
- **Terminals.** On Windows, one thread reads and writes every agent's terminal through a completion port.

## Islands

An island owns its data and offers a few clear interfaces. Each crate is an island. Its modules are child islands, down
to one file. The code outside an island's children is its layer.

`framework/islands.json` defines the islands (ARCH-21). A crate may depend only on
crates at lower levels, except for dependencies that only its tests use.

| Field | Meaning |
| --- | --- |
| `levels` | The crates by level, the highest level first |
| `does`, `never` | What the island is responsible for, and what it must not do |
| `uses` | The islands it may use. `tests_use` adds those that only its tests use. |
| `gives` | The island's contracts. Each states what other islands may use the listed items for (`for`), what the island guarantees (`promises`) and what happens if an operation fails (`on_error`). |
| `names` in a contract | For each receiving island, exactly the items it uses. An entry is a Rust path relative to the providing crate, such as `interface::Cli`, and names a type, trait, function, constant or macro, never a whole module. |
| `members` | For each type or trait in the contracts, the functions, methods and constants that other islands may use. Leave out public fields and enum variants. |
| `islands` | The child islands. Each has a `does` and may have `never`, `uses`, `gives`, `members` and `islands`. |
| `shares` | The source files that other crates compile directly |
| `words` | Key terms with their exact definitions in `glossary.md` |
| `rule_sections` | The sections that every CLI rule file has |

Only a crate can have `tests_use` or `shares`.

- **Boundary.** A child island has a boundary if it declares `uses` (even an empty list), `gives` or `islands`. To use
  another crate, or an island with a boundary in another branch of the same crate, it must list that island in `uses`,
  and a contract must give it the names it uses. It cannot use items of its parent's layer or of the layer of any other
  ancestor.
- **Inherited names.** A child uses the list of names that its parent has from a providing island, unless that island
  lists names for the child itself. Then only the child's list applies.
- **No boundary.** A child with only `does`, or with `does` and `never`, has no boundary. Its code counts as part of its
  parent, and other code in the parent needs no contract to use it. If the child depends directly or indirectly on the
  parent's layer, no sibling with a boundary can use it.
- **Cycles.** Dependencies between siblings must not form a cycle, with or without boundaries.
- **Outside the parent.** If a child depends on an island outside its parent, the parent's `uses` must cover that
  dependency too. An island in `uses` also covers its descendants. A contract between crates lists `names` for the
  receiving crate as a whole, not for its child islands.
- **Files.** Each child island has its own source file or folder. An inline `mod` block counts as part of the file that
  contains it. If an island lists children, every source file in it except its root file must belong to one of them.

`ci/check_islands.py --write` generates the table and the lists below.

<!-- generated: islands -->
| Level | Island | Does | Never | Uses |
| --- | --- | --- | --- | --- |
| 3 | [facade](islands/facade.md) | Handles Shell commands and calls from CLI hooks in the `facade` program. Starts the keeper and the daemon. Acts like `kubectl` in Kubernetes. | Makes exceptions for individual CLIs or decides which agents a caller may reach. | daemon, drivers, kernel, keeper, screen, base |
| 2 | [daemon](islands/daemon.md) | Decides who may send messages to whom, what to save, whom to notify, when messages are due and which machine runs each agent. Acts like a scheduler's brain. Its child islands follow the layered design of a Java web application. | Hard-codes CLI names or manages a CLI's process or terminal directly. Contains code that makes CLI-specific decisions or carries out CLI-specific steps. | kernel, base; in tests also drivers |
| 2 | [drivers](islands/drivers.md) | Keeps each built-in CLI's driver in its own folder. The driver consists of the CLI's rule file and any code needed to implement behavior the file cannot describe. The kernel calls that code as needed. Each driver acts like a container runtime plugin for Kubernetes. | Starts a process outside `on_hook`, touches a terminal, opens the store, or uses another CLI's driver. | kernel, base; in tests also screen |
| 1 | [kernel](islands/kernel.md) | Starts, resumes and stops agents. Types text into their terminals, checks that messages were submitted, reads each agent's state and cleans up after each run. Acts like a scheduler's hands, carrying out its decisions. In Kubernetes terms, it combines the roles of the kubelet and the Container Runtime Interface (CRI). | Hard-codes CLI names or screen layouts, opens the daemon's store or decides who may send messages to whom. Contains code that makes CLI-specific decisions or carries out CLI-specific steps. | screen, base; in tests also drivers |
| 1 | [keeper](islands/keeper.md) | Holds CLI processes and their terminals so agents can keep running while one daemon replaces another. Acts like a containerd shim. | Interprets CLI behavior, screen contents or messages. | base |
| 0 | [base](islands/base.md) | Provides shared data types, protocols, settings, paths, text for models and access to operating system services. Acts like `libc` plus a set of protocol definitions. | Makes policy decisions for other islands. Contains code that makes CLI-specific decisions or carries out CLI-specific steps. | none |
| 0 | [screen](islands/screen.md) | Emulates a terminal without a window. It converts CLI output into screen cells, tracks the cursor and extracts the CLI's status reports. Acts like a terminal emulation library. | Performs I/O itself. Contains code that makes CLI-specific decisions or carries out CLI-specific steps. | none |
| 0 | [relay](islands/relay.md) | Forwards MCP lines between a CLI and the daemon through `facade-mcp`, even while one daemon replaces another. The relay rejects a request on its own only if another request with the same ID is still pending. Acts like a pipe. | Changes an MCP line, invents a tool result or depends on another Facade Framework crate. | none |

The facade crate has these child islands:

- `facade/arguments`: Defines Shell commands and their arguments. Reports usage errors before the Shell connects to the daemon.
- `facade/help`: Provides help pages and examples for public commands.
- `facade/output`: Prints results to standard output and formats tables, agent addresses and exit information.
- `facade/errors`: Turns failures into error messages, tips and exit codes.
- `facade/daemon_client`: Connects to the daemon. Starts Facade Framework if needed and handles takeovers from older builds. Reports startup and takeover progress to the editor and installers.
- `facade/commands`: Runs agent commands and `facade status` over an existing connection and prints the results.
- `facade/attach`: Displays an agent's screen in the person's terminal. Forwards keystrokes, mouse input and terminal size changes to the agent.
- `facade/hooks`: Handles `facade hook`. Records the session a CLI reports and prints any text the CLI's driver returns. Exits with code 0 even on error (SHELL-22).
- `facade/machine`: Runs `facade machine` commands and connects machines over SSH.
- `facade/upgrade`: Runs the installer for a newer release and reports the result.

The daemon crate has these child islands:

- `daemon/access`: Handles requests from local clients, MCP relays and other machines. Checks the caller's identity, routes each request to the responsible island and returns the response. Acts like a controller in a Java web application.
  - `daemon/access/server`: Accepts connections on the daemon's socket, reads requests in order and sends responses and change notifications.
  - `daemon/access/calls`: Routes each Daemon API request from a local client or another machine to the island that handles it.
  - `daemon/access/topics`: Notifies clients of changes to the agents, machines, messages and terminals they watch.
  - `daemon/access/relays`: Identifies the run or Guest behind each MCP relay and recognizes the relay again after a new daemon takes over.
  - `daemon/access/mcp`: Defines the schemas for Facade Framework's MCP tools, checks requests and returns tool results.
- `daemon/control`: Starts, resumes, stops, renames and removes agents on this machine and on other machines. Adds Guests to the agent list and tracks each run until the daemon saves its exit. Acts like a service in a Java web application.
  - `daemon/control/start`: Assigns the new agent a number, session and name. Saves the agent record together with the first prompt, if any. Installs the run before adding the agent to the list.
  - `daemon/control/resume`: Lists sessions available to resume and resumes the selected session on the machine where it is saved.
  - `daemon/control/stop`: Accepts stop requests in order and handles up to 32 at a time, independently of the limit on starts and resumes. Removes stopped or expired agents.
  - `daemon/control/runs`: Handles events from each run, records the session and exit, and recovers runs from the previous daemon.
  - `daemon/control/guests`: Adds Guests to the agent list and removes each Guest when its connection ends.
  - `daemon/control/launch`: Prepares the CLI entry, environment, terminal size and colors for a start or resume.
  - `daemon/control/startup_slots`: Limits concurrent CLI starts and resumes. When all startup slots are in use, Shell and editor requests wait and model requests fail immediately.
  - `daemon/control/locations`: Lists available folders and worktrees, checks the folder for a new agent and creates worktrees.
- `daemon/bus`: Saves messages and delivers them in order. Writes notices for agents and tells an agent's creator if delivery of the first prompt fails. Acts like a service in a Java web application.
  - `daemon/bus/messages`: Tracks each message from the time the daemon assigns it a number until the outcome is final. Handles inbox reads.
  - `daemon/bus/delivery`: Routes messages in order to the recipient's typist, inbox or machine. Resumes pending deliveries after a restart.
  - `daemon/bus/notices`: Notifies managed agents and Guests when an agent they started is waiting, is in Error or has exited. Also reports failed deliveries.
  - `daemon/bus/command_replies`: Passes the first reply back to `facade send -r` if the command is still waiting.
- `daemon/network`: Connects this machine to others. Finds local and remote agents within the caller's reach and routes each request to the machine that handles it. Acts like a service in a Java web application.
  - `daemon/network/wire`: Reads and writes requests and responses in a machine session, starting with the `hello` exchange.
  - `daemon/network/activity`: Tracks work in a machine session and sets the deadline for closing an idle connection.
  - `daemon/network/session`: Handles requests, responses and watches for the lifetime of one connection between two machines.
  - `daemon/network/ssh`: Opens SSH connections to other machines and explains any connection failures.
  - `daemon/network/connections`: Manages live connections, chooses a route to each machine, forwards requests and watches, and reopens saved connections.
  - `daemon/network/machines`: Admits other machines, assigns each an address and handles requests to list, rename or remove machines.
  - `daemon/network/directory`: Finds the local or remote agent named in a request. Asks other machines for their agent lists.
  - `daemon/network/lookup`: Matches a name, number or address only against agents within the caller's reach.
  - `daemon/network/remote_agents`: Keeps the agent list from each connected machine so clients can watch agents across all machines.
- `daemon/records`: Manages the store and the list of local agents, including their numbers and names. Tracks the work that keeps the daemon running. Acts like a repository in a Java web application.
  - `daemon/records/store`: Keeps agents, messages, machines and Guests in one SQLite database.
  - `daemon/records/lifecycle`: Tracks work in progress, determines when the daemon exits, coordinates handover to a newer daemon and maintains the daemon's log.
  - `daemon/records/agents`: Maintains the local agent list, combines each agent's record with the status of its run and assigns agent numbers and names.
  - `daemon/records/catalog`: Provides the installed CLI catalog and looks up CLIs by rule name. Installs the catalog on first use in tests.
  - `daemon/records/time_limits`: Defines request and delivery deadlines and how long the store keeps records.
- `daemon/request`: Validates request IDs, calculates the time left before a request's deadline and tracks cancellation requests.
- `daemon/errors`: Selects which error details the daemon sends to clients and other machines. Converts errors from other machines to the daemon's internal format.

The kernel crate has these child islands:

- `kernel/runtime`: Starts, resumes and stops agents. Sends input to their CLIs, displays their screens and reports events for each run. Acts like the kubelet in Kubernetes.
  - `kernel/runtime/agent`: Runs one task per agent. Each task manages the agent's terminal and screen, sends input to the CLI and determines the agent's state.
    - `kernel/runtime/agent/actor`: Processes one agent's events in order and passes information between the components that handle them.
    - `kernel/runtime/agent/enter`: Checks later screen frames to see whether the CLI accepted the text the person submitted with Enter.
    - `kernel/runtime/agent/person`: Recognizes keystrokes from an attached terminal. Can briefly delay Enter to give the CLI time to display the preceding input.
    - `kernel/runtime/agent/card`: Tracks the text the person enters in the input box so the agent's card can show the submitted line.
    - `kernel/runtime/agent/typist`: Processes typing requests and messages one at a time and records the outcome of each delivery.
    - `kernel/runtime/agent/terminal`: Reads from and writes to the terminal. Distinguishes output that was already available before a write from output that arrived later.
    - `kernel/runtime/agent/screen`: Logs screen changes to disk and replays the log to restore the agent's screen. Captures one frame for all readers and reuses it until the screen changes.
    - `kernel/runtime/agent/reading`: Reports the state of the input box to clients based on the last complete frame and subsequent edits.
    - `kernel/runtime/agent/state`: Determines the agent's state from run details, CLI reports and screen frames. Saves information that the screen alone cannot provide after recovery.
    - `kernel/runtime/agent/viewers`: Sends screen changes to viewers and a full frame to any viewer that missed output.
    - `kernel/runtime/agent/readiness`: Schedules the driver's start keys and plans answers to authorized startup questions.
    - `kernel/runtime/agent/startup`: Limits how long a CLI may take to become ready. Checks whether the account has reached its `inotify` instance limit when a CLI misses its startup deadline on Linux.
  - `kernel/runtime/runs`: Prepares each CLI run, asks the keeper to start and stop the CLI, and cleans up after the run.
    - `kernel/runtime/runs/keeper_link`: Manages the connection to the keeper.
    - `kernel/runtime/runs/registry`: Retains a copy of each run's terminal for reconnection and keeps the first exit report until the run is released.
    - `kernel/runtime/runs/preparation`: Chooses which session to resume, builds the launch command, writes the run's files and tracks the session the CLI reports. Keeps the shared file paths for each run in memory. On exit, passes the driver only the files that no other run of that CLI may read.
  - `kernel/runtime/events`: Sends each run's events to the daemon in order.
  - `kernel/runtime/ledger`: Defines how the typist checks for pending messages, records or undoes the start of a paste and reports each delivery's outcome to the daemon.
  - `kernel/runtime/recovery`: Restores agents from the previous daemon's records and reconnects to the runs the keeper still holds.
  - `kernel/runtime/catalog`: Provides the installed CLI catalog and looks up CLIs by rule name. Installs the catalog on first use in tests.
- `kernel/interface`: Maintains the CLI catalog, defines the rule file format and driver interface, and provides algorithms shared across CLIs. Acts like the Container Runtime Interface (CRI) in Kubernetes. `kernel/runtime` calls the interface, and each driver implements it.
  - `kernel/interface/entries`: Reads the `clis` table in `facade.json` and resolves the program, arguments and environment for a launch.
  - `kernel/interface/arguments`: Parses CLI arguments.
  - `kernel/interface/environment`: Filters inherited variables, sets up the run's environment and restores values for child runs.
  - `kernel/interface/launch`: Handles model and effort options, builds the launch command and prepares the file contents and launch notes for a start or resume. Defines the hooks a driver can use when a run starts or ends, for example to add or remove shared project entries.
  - `kernel/interface/mcp`: Provides the values a driver uses to write the MCP server entry for Facade Framework on each run.
  - `kernel/interface/tools`: Defines how drivers prepare tools, handle hooks and identify a run's relay.
  - `kernel/interface/history`: Defines `SavedSession` and provides shared functions to match saved sessions by folder and ID, choose session titles and report errors reading session history.
  - `kernel/interface/hooks`: Reads the session reported by a standard `SessionStart` hook and saves it in the run's folder.
  - `kernel/interface/session`: Interprets session reports, maintains the run's session file and looks up saved sessions. Determines whether to continue the previous session, start a new one or refuse the resume request.
  - `kernel/interface/start_keys`: Defines the plan for keys that a driver has pressed after its CLI starts and before the first message.
  - `kernel/interface/typing`: Encodes keys, pastes and parts of messages as terminal input.
  - `kernel/interface/input_box`: Locates the input box where text appeared and reads its contents in later frames.
  - `kernel/interface/reading`: Captures screen frames and interprets the CLI's screen and reports to determine its state and detect waits.
  - `kernel/interface/rule_text`: Locates keys in CLI rule files for error messages, reads optional fields and checks literal strings.

The base crate has these child islands:

- `base/protocol`: Defines the daemon and keeper APIs, the versions they support and how to read and write their messages. Provides a blocking client for the daemon. Acts like a set of interface definitions.
  - `base/protocol/api_v1`: Defines the operations, topics and frames of the daemon and keeper APIs. Negotiates the protocol version and provides a blocking client for the daemon.
  - `base/protocol/address`: Reads and writes the addresses of agents, machines and messages.
  - `base/protocol/launch`: Uses environment variables to tell the daemon which terminal colors the Shell reports and whether the run is unattended.
  - `base/protocol/key_input`: Checks key names and encodes keys as terminal input.
  - `base/protocol/program_resume`: Reads OSC 7577, the public protocol with which a program in a terminal names the command that resumes it.
  - `base/protocol/stop_receipt`: Records the keeper's acceptance of a request from an agent's creator to stop that agent.
  - `base/protocol/base64`: Encodes terminal bytes as Base64 strings for JSON and decodes those strings back into bytes.
- `base/bootstrap`: Installs Facade Framework's programs, starts the keeper and the daemon, and connects to other machines over SSH. Acts like `installd` and `init` combined.
  - `base/bootstrap/start`: Starts the keeper and the daemon using the installed programs. Can switch the launchers to this build before startup if neither service is running. On Windows, it can start these services in the user's desktop session.
  - `base/bootstrap/ssh`: Builds commands to connect to another machine over SSH and install Facade Framework there. Manages the keys for these connections.
  - `base/bootstrap/installer`: Looks up releases and builds commands to run the published installer.
  - `base/bootstrap/install`: Installs each build of Facade Framework in its own folder and selects the build the launchers run.
  - `base/bootstrap/service`: Manages the keeper and daemon locks for each Facade home, starts the service processes and records each startup attempt.
- `base/settings`: Reads `facade.json` and reports any problems it finds. Creates the file from a template if it is missing.
- `base/texts`: Provides instructions and MCP tool definitions for models. Also defines messages that the daemon and the Shell share.
- `base/platform`: Provides access to files, processes, sockets, terminals and other operating system services. Identifies this build. Acts like `libc`.
  - `base/platform/terminal_lines`: Sends and receives keeper protocol lines that can carry a terminal. Sets the maximum length of a protocol line.
  - `base/platform/console`: Reads keystrokes, mouse events and window size changes from the person's terminal while it displays an agent.
  - `base/platform/clipboard`: Copies text to the clipboard on the person's computer.
  - `base/platform/terminal`: Reads from and writes to an agent's terminal.
  - `base/platform/sockets`: Provides the client and server ends of connections to the keeper and the daemon.
  - `base/platform/programs`: Locates programs, builds commands to run them and formats commands for display. Quotes arguments for POSIX shells and PowerShell and encodes PowerShell scripts.
  - `base/platform/process`: Identifies processes, reads their details, reports when they end and signals process groups.
  - `base/platform/system`: Identifies the operating system and provides access to the login environment, environment variables, resource limits and random numbers.
  - `base/platform/paths`: Locates the Facade home, its folders and the sockets for the keeper and the daemon. Encodes the path to the Facade home so it can appear on a command line without quotes.
  - `base/platform/files`: Creates private files and folders, reads small files, lists folder contents, compares paths and saves changes to disk. Opens SQLite databases in read-only mode.
  - `base/platform/jsonc`: Parses JSON with comments and optionally allows trailing commas. Reads JSON from files and merges JSON values.
  - `base/platform/jsonl`: Reads complete records from the start of a file with one JSON object per line. Can also read the final records and scan the middle of the file for the last string value of a field in records of a specified type.
  - `base/platform/mcp_config`: Adds or removes a server entry in the `mcpServers` object of a JSON file. Preserves the user's other settings.
  - `base/platform/log`: Writes log entries and removes entries older than 30 days from service logs.
  - `base/platform/build`: Identifies this build and determines whether one build takes over from another.
  - `base/platform/perf`: Records performance measurements in builds that enable them.
  - `base/platform/task`: Runs blocking work on the current thread.
  - `base/platform/test_points`: Lets scenario tests pause the program, record when it reaches a given point, simulate a failure or change a time limit. These controls require debug assertions.
  - `base/platform/io_thread`: Handles terminal reads and writes on Windows and reports when a process exits.
  - `base/platform/windows_token`: Identifies the Windows accounts at both ends of a connection.
- `base/model`: Defines the shared data types for agents, machines, messages, processes and terminals. Formats and parses timestamps.
  - `base/model/agent`: Defines an agent's identity, state, tools, session and launch command. Provides short descriptions of the agent's state and how its run ended.
  - `base/model/machine`: Defines a machine's identity, state and working locations. Recognizes full machine IDs. For queries across machines, it also defines how to represent each machine's result or the reason it did not respond.
  - `base/model/message`: Defines messages, delivery status and agent start results. Checks message text against the limits and describes delivery failures.
  - `base/model/error`: Defines the errors that the APIs return and the reason codes they contain.
  - `base/model/process`: Defines the identity, state and exit details of a process.
  - `base/model/terminal`: Defines terminal sizes, colors and the state of the input box. Removes control characters from text for display.
  - `base/model/time`: Formats and parses UTC timestamps.
  - `base/model/space`: Recognizes the same whitespace characters as JavaScript's `trim` so Facade Framework and the editor trim text the same way.

The screen crate has these child islands:

- `screen/terminal`: Manages alacritty's grid, terminal modes and parser. Collects the replies alacritty generates for the CLI.
- `screen/units`: Splits CLI output into complete characters, escape sequences and control strings.
- `screen/sequences`: Determines how each part of the CLI's output affects the screen and whether to send it to viewers.
- `screen/program_status`: Reads the status that a CLI reports with OSC 7501.
- `screen/kept_modes`: Tracks terminal modes that alacritty keeps private so a redraw can restore them.
- `screen/mouse`: Tracks the CLI's mouse modes and encodes wheel events in the format they require.
- `screen/view`: Gives readers access to the visible cells, their styles and the cursor.
- `screen/read`: Reads text from the screen and scrollback. Joins wrapped rows into a single line.
- `screen/redraw`: Generates terminal output that reproduces the agent's screen in a viewer's terminal.
- `screen/selection`: Retains the visible rows and their styles so the person can select and copy text with the mouse.
- `screen/resize`: Resizes the screen and reflows stored scrollback rows the same way alacritty reflows its own.
- `screen/restart`: Prepares the terminal for the CLI to restart.
- `screen/scrollback`: Keeps the newest scrollback rows in alacritty and moves older ones to the store.
- `screen/store`: Stores older scrollback rows within a fixed memory budget.
- `screen/compact`: Compresses blocks of rows to a few bytes per cell and reconstructs each row exactly.
<!-- end generated: islands -->

## Crate index

From `framework/`, append the arguments in the Tests column to
`scripts/test-all.sh target/<name>.log -- --locked`.

| Crate | Tests |
| --- | --- |
| `facade-base` | `-p facade-base --test protocol_files` |
| `facade-screen` | `-p facade-screen --lib` |
| `facade-kernel` | `-p facade-kernel` |
| `facade-drivers` | `-p facade-drivers` |
| `facade-keeper` | `-p facade-scenarios --test keeper` |
| `facade-relay` | `-p facade-scenarios --test mcp_relay` |
| `facade-daemon` | `-p facade-scenarios --test protocol` |
| `facade` | `-p facade-scenarios --test cli --test commands` |

## Change guide

- **Adding a dependency or exposing an item to another island.** Update `framework/islands.json` first, then the code. Run
  `python3 -B ci/check_islands.py --write` from the repository root (ARCH-21). Then run the
  [reference checks](engineering.md#reference-checks).
- **Concurrency.** Record changed process responsibilities or constraints in [Processes](#processes)
  and the affected island guide. For a new daemon lock, update the [lock order](islands/daemon.md#invariants) (ARCH-5).
- **A new operation that spans islands.** Add an ARCH rule that specifies the order of the effects. Add a scenario test.
