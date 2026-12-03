# Contribuir a Facade Code

> Esta es una traducción de [CONTRIBUTING.md](../../../CONTRIBUTING.md). Si ambos difieren, prevalece el archivo en inglés.

Gracias por su ayuda. Facade Code es un orquestador multiagente para VS Code: ejecuta CLI de agentes como Claude Code y Codex junto a su código y les permite trabajar juntos, entre ventanas y máquinas. Se desarrolla en abierto en [github.com/y5ez3g/facadecode](https://github.com/y5ez3g/facadecode) en forma de tres productos:

| Producto | Qué es | Código |
| --- | --- | --- |
| Facade Framework | Ejecuta las CLI de agentes en sus máquinas, con `facade` para personas y scripts, y `facade-mcp` para agentes y aplicaciones | `framework/`, en Rust |
| Facade Extension | Lleva esos agentes a VS Code: un panel de agentes y sus terminales | `extension/`, en TypeScript |
| Facade IDE | Una bifurcación (fork) de VS Code con una barra de espacios de trabajo para proyectos, worktrees y equipos de agentes, en versión previa | `ide/`, en TypeScript |

Esta guía explica cómo notificar un error o proponer una idea, cómo compilar y probar cada producto y cómo llega un cambio a `main`. Notifique las vulnerabilidades de seguridad de forma privada, como indica [SECURITY.md](SECURITY.md). Los agentes de programación siguen además [AGENTS.md](../../../AGENTS.md).

## Errores e ideas

Las issues son para errores e ideas. Para saber cómo funciona Facade Code, lea el [README](README.md) y la [documentación](../../README.md); un fallo en ellos es un error como cualquier otro.

Busque primero entre las [issues existentes](https://github.com/y5ez3g/facadecode/issues) y después abra una con la plantilla Bug report o Feature request. En Facade IDE, Help > Report Issue (Ayuda > Notificar problema) abre una con su versión ya rellenada.

En el caso de un error, indique:

- qué hizo, qué esperaba y qué ocurrió en su lugar;
- qué producto y qué versión, como muestra la tabla siguiente, y su sistema operativo;
- si es un problema de un agente, qué CLI de agente y qué versión;
- las líneas de registro que muestren el problema, si las hay, tras quitar los tokens, las claves y demás datos privados. Facade Framework guarda sus registros en `framework/logs/` dentro de su Facade home, que es `~/.facade` salvo que `FACADE_HOME` indique otra carpeta.

| Producto | Dónde encontrar su versión |
| --- | --- |
| Facade Framework | `facade --version`, que muestra `facade <build>`. Facade IDE instala un comando con el mismo nombre; cuando este aparece primero en su PATH, obtiene en su lugar el número de versión del IDE, con su versión de VS Code al lado. |
| Facade Extension | La versión de Facade Code en la vista Extensions (Extensiones) de VS Code |
| Facade IDE | Help > About (Ayuda > Acerca de) |

En el caso de una idea, explique qué quiere conseguir, no solo el cambio que tiene en mente.

Un problema de la propia CLI de agente, como Claude Code o Codex, corresponde al proveedor de esa CLI. Notifíquelo aquí cuando Facade Code inicie una CLI, la lea o escriba en ella de forma incorrecta.

## Compilar y probar

Cada producto se compila por separado, desde su carpeta. Las pruebas de Facade Framework y de Facade Extension están aisladas: usan Facade homes y perfiles de editor temporales, con CLI de agentes ficticias, de modo que nunca tocan sus propios agentes, su editor ni sus cuentas de CLI. Haga lo mismo cuando pruebe a mano una compilación: use un Facade home temporal, como muestra [framework/README.md](../../../framework/README.md#try-it-in-a-temporary-facade-home), y carpetas de editor nuevas.

### Facade Framework

Instale Rust con [rustup](https://rustup.rs). En `framework/`, `rustup toolchain install` instala la versión que fija `rust-toolchain.toml`. En Windows, la compilación de Rust usa la cadena de herramientas MSVC.

```sh
cd framework
cargo build
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
scripts/test-all.sh               # en Windows, en PowerShell: scripts\test-all.ps1
```

`scripts/test-all.sh` ejecuta todas las pruebas en su propia carpeta temporal y falla cuando una prueba falla, escribe en la carpeta personal o deja un proceso tras de sí. [Pruebas de Facade Framework](../../framework/quality/testing.md#commands) describe las demás comprobaciones, como la comprobación de compilación de cada commit y la prueba de estrés.

### Facade Extension

Instale Node 24, la versión que indica `extension/.nvmrc`.

```sh
cd extension
npm ci
npm run compile
npm test
node scripts/l10n.mjs check
npm run package
npm run test:package
npm run test:integration          # en Linux: xvfb-run -a npm run test:integration
```

`npm run package` toma los programas de Facade Framework de la versión que indica `facadeFrameworkVersion` en `extension/package.json`; si su cambio afecta a `framework/`, defina `FACADE_FRAMEWORK_PROGRAMS=source` para compilarlos a partir de esa carpeta. La suite de integración ejecuta el VS Code oficial que indica `VSCODE_EXECUTABLE`, con su propio perfil y CLI ficticias. Defina esa variable en Linux y Windows; en macOS, la instalación estándar es la predeterminada. [Pruebas de Facade Extension](../../extension/quality/testing.md#commands) ofrece los detalles.

### Facade IDE

Instale Node 24, la versión que indica `ide/.nvmrc`; la instalación rechaza otras versiones mayores.

```sh
cd ide
npm install
cp node_modules/@vscode/codicons/dist/codicon.ttf src/vs/base/browser/ui/codicons/codicon/
npm run gulp compile-extensions
npm run transpile-client
./scripts/code.sh --user-data-dir=<new folder> --extensions-dir=<new folder>
```

Los pasos `cp` y `compile-extensions` son necesarios una vez después de instalar: sin ellos, cada icono es un recuadro vacío y las extensiones integradas no llegan a activarse. Antes de una pull request, ejecute las comprobaciones y las pruebas que cubren su cambio:

```sh
npm run valid-layers-check
npm run stylelint
npm run gulp -- hygiene
./scripts/test.sh --grep <pattern>
```

En Windows, use `scripts\code.bat` con las mismas opciones, y `scripts\test.bat`. [Ingeniería del IDE](../../ide/engineering.md#working-on-it) explica cada paso, y [Publicación del IDE](../../ide/release.md) describe cómo compilar los instaladores.

### Documentación

Desde la raíz del repositorio, con Python 3.12, `python3 -B ci/check_docs.py` comprueba que cada enlace relativo de la documentación lleva a un archivo y que cada ID de regla que cita el código está definido. Un cambio solo en la documentación se valida con esta comprobación, no con las suites de pruebas del código, salvo que modifique una página que lee el código: las páginas de las API del daemon y del keeper en `docs/framework/spec/interfaces/`, que comprueban las pruebas de protocolo de Facade Framework, o `docs/process/ci-acceptance.md`, que debe ser igual a lo que imprime `python3 -B ci/acceptance.py table`. En Windows, ejecute el `python` de Python 3.12 en lugar de `python3`, y genere la tabla con `python -X utf8 -B ci/acceptance.py table`.

## Hacer un cambio

### Antes de empezar

- **El comportamiento parte de su especificación.** Abra primero una issue para debatir un cambio de comportamiento, o indique la regla que implementa. Facade Framework y Facade Extension especifican su comportamiento como reglas numeradas, como `NET-12` o `PICK-3`, en [docs/framework/](../../framework/README.md) y [docs/extension/](../../extension/README.md). Las funcionalidades de Facade IDE se especifican en [docs/ide/](../../ide/).
- **Las interfaces publicadas y los datos almacenados requieren primero la aprobación del propietario del repositorio.** Esto abarca los protocolos del daemon y del keeper, la base de datos, los ID y los archivos que guardan los productos, como indica la [revisión de compatibilidad](../../framework/islands/engineering.md#compatibility-contracts) (ENG-8).
- **Los archivos README requieren primero la aprobación del propietario**, antes de crear, editar, eliminar, traducir, renombrar o mover un README, como indica la regla [aprobación de los README](../../../AGENTS.md#readme-approval).
- **Es el propietario quien inicia las actualizaciones de dependencias.** Un cambio que necesite una dependencia nueva o distinta explica por qué e incluye el cambio de su archivo de bloqueo en el mismo commit (DEV-6).
- **Manténgalo simple.** Las revisiones aplican los [principios de producto](../../framework/islands/engineering.md#product-principles) del propietario: primero, haga excelente el camino normal; añada complejidad solo ante un agujero de seguridad o una pérdida de datos en el camino normal; construya la versión más simple y optimice solo después de que falle una prueba de estrés; no escriba código ni pruebas para un problema que nadie ha visto.

### Especificación, código y pruebas, juntos

- Cambie primero la regla que rige el comportamiento, luego las páginas que la citan y después el código. Los documentos se modifican en el mismo cambio que el código (ENG-10).
- En los comentarios del código, los nombres de las pruebas y los mensajes de commit, cite los ID de las reglas que un cambio implementa o modifica. Un ID publicado nunca se reutiliza.
- Las pruebas unitarias cambian junto con el código que cubren, y la corrección de un error que se ha manifestado va acompañada de una prueba que falla sin ella (ENG-17, DEV-21). En Facade IDE, todo cambio llega con pruebas ([reglas de ingeniería](../../ide/engineering.md#engineering-rules)). Vuelva a ejecutar por separado una prueba que falla antes de sacar una conclusión (ENG-22).
- Facade Extension traduce en el mismo cambio todo texto que lee una persona, y los paquetes de idioma de Facade IDE no se compilan si hay un texto sin traducir; consulte [Localización](#localización).

### Ramas e historial

Cree la rama a partir de `main` con el nombre `feature/<number>-<name>` y el siguiente número que no use ninguna rama local ni remota. `main` solo admite fusiones `--no-ff`, tras una revisión, de modo que cada pull request llega como un commit de fusión ([disciplina de ramas](../../ide/engineering.md#branch-discipline)). Los productos difieren en el aspecto de los commits propios de una rama.

En Facade Framework y Facade Extension, una rama es una línea recta ([historial](../../framework/islands/engineering.md#history)):

- La rama es `main` seguida de un commit por cada isla que modifica: sin commits de fusión, sin commits de trabajo en curso y sin ningún `fixup!` pendiente cuando se fusiona (ENG-2). Una isla (island) es una parte del código con su propia interfaz, que figura en la arquitectura de cada producto ([Framework](../../framework/islands/architecture.md#islands), [Extension](../../extension/islands/architecture.md#islands)); un cambio en una isla es un commit.
- En `framework/`, cada commit compila y Cargo deja `Cargo.lock` tal como está (ENG-3). La CI compila cada commit de una pull request que modifica `framework/`.
- Para responder a una revisión, añada un commit `fixup! <title of the commit it fixes>` y haga squash de los fixups con `git rebase --autosquash <base>` antes de la fusión.

En Facade IDE, una rama usa fusiones ([disciplina de ramas](../../ide/engineering.md#branch-discipline)):

- Fusione, nunca haga rebase, para que el historial muestre dónde empezó y dónde terminó una funcionalidad.
- Mantenga juntos los archivos de Facade IDE y, en los archivos de VS Code, añada hooks opcionales en lugar de reescribir su lógica, para que fusionar una versión más reciente de VS Code siga siendo barato. Cada funcionalidad tiene un interruptor, y al desactivarlo se obtiene VS Code original; el área de trabajo, que es el producto, es la excepción. El paso a una versión más reciente de VS Code es un cambio independiente y revisado, nunca parte de una funcionalidad.

Una rama no debe modificar `ide/` junto con `framework/` o `extension/`. Divida un cambio así en una rama para `ide/` y otra para el resto, de modo que cada una siga su propia regla.

### Mensajes de commit

Los mensajes de commit se escriben en inglés. Para Facade Framework y Facade Extension, el título es `<crate or module>: <what it does>`, como `daemon: …`, `panel: …`, `extension tests: …` o `docs/extension: …`. El cuerpo indica de qué se encarga la parte modificada, cómo se divide y qué comportamiento cambió, y cita los ID de las reglas. Igual que el código y sus comentarios, un mensaje dice lo que hace el código: sin términos de proceso, como island, freeze, spec o step, y sin enlaces a archivos de planificación (ENG-4).

```text
daemon: keep a Guest's YOLO through a daemon restart

A Guest keeps the YOLO it read when it joined until its connection ends, also when the daemon restarts (SEC-7).
```

Este ejemplo solo muestra la forma; no es un cambio real.

## Pull requests

- Abra la pull request hacia `main` e indique:
  - qué cambia y por qué, y los ID de las reglas que implementa o modifica;
  - qué comprobaciones ejecutó, con sus resultados, y cuáles no pudo ejecutar, como la suite de integración en un sistema operativo del que no disponga.
- La CI se ejecuta según las rutas que modifica una pull request: `Framework checks` para `framework/`; `Extension checks` para `extension/`, `framework/` y `docs/extension/`; `Extension Remote SSH` para el código de Facade Extension y de Facade Framework; y `CI acceptance shadow` para ambos productos, su documentación y `ci/`. Facade IDE no tiene ningún workflow de pull request, así que ejecute usted mismo sus comprobaciones. Corrija lo que falle.
- Nada llega a `main` sin revisión. El propietario fusiona cada pull request y publica cada versión.

## Localización

- **Facade Extension** distribuye todo texto que lee una persona en inglés y en once idiomas, `zh-cn`, `zh-tw`, `pt-br`, `es`, `ru`, `de`, `ja`, `fr`, `ko`, `tr` y `pl`, en el mismo cambio que el código que lo muestra (DEV-18). Muestre un texto mediante `vscode.l10n.t` o una clave de manifiesto `%key%`, ejecute `node scripts/l10n.mjs export`, traduzca los textos nuevos en `extension/l10n/` y ejecute `node scripts/l10n.mjs check` (DEV-19). Facade Framework, Facade Extension, CLI, YOLO y los nombres de las CLI no se traducen (DEV-20).
- **Facade IDE** habla los mismos once idiomas mediante paquetes de idioma integrados. Los textos en inglés de Facade están en `ide/locales/facade.i18n.en.json`, y la traducción de cada idioma, en `ide/locales/<folder>/facade.i18n.json`; `node build/lib/facade/checkTranslations.ts`, ejecutado en `ide/`, los comprueba, como indica [Localización del IDE](../../ide/localization.md).
- **Documentos del repositorio:** [docs/locales/](../README.md) contiene las traducciones del README, de esta guía y de la política de seguridad. Siguen a los archivos en inglés, que prevalecen cuando ambos difieren.

## Licencia

Al contribuir, acepta que sus contribuciones queden bajo la [licencia MIT](../../../LICENSE.txt) del proyecto. No hay ningún acuerdo de licencia de colaborador que firmar ni ningún sign-off que añadir.
