# Contribuir a Facade Code

> Esta es una traducción de [CONTRIBUTING.md](../../../CONTRIBUTING.md). Si ambos difieren, prevalece el archivo en inglés.

Facade Code ejecuta CLI de agentes como Claude Code y Codex junto a su código y permite que los agentes colaboren entre ventanas y máquinas. Desarrollamos dos productos de forma abierta en [github.com/y5ez3g/facadecode](https://github.com/y5ez3g/facadecode).

| Producto | Qué es | Código |
| --- | --- | --- |
| Facade Framework | Ejecuta las CLI de agentes en sus máquinas, con `facade` para personas y scripts, y `facade-mcp` para agentes y aplicaciones | `framework/`, en Rust |
| Facade Extension | Lleva esos agentes a VS Code: un panel de agentes y sus terminales | `extension/vscode/`, en TypeScript |

Esta guía explica cómo notificar un error o proponer una idea, cómo compilar y probar cada producto y cómo llega un cambio a `main`. Notifique las vulnerabilidades de seguridad de forma privada, como indica [SECURITY.md](SECURITY.md). Los agentes de programación siguen además [AGENTS.md](../../../AGENTS.md).

## Errores e ideas

Las issues son para errores e ideas. Para saber cómo funciona Facade Code, lea el [README](README.md) y la [documentación](../../README.md); un fallo en ellos es un error como cualquier otro.

Busque primero entre las [issues existentes](https://github.com/y5ez3g/facadecode/issues) y después abra una con la plantilla Bug report o Feature request.

En el caso de un error, indique:

- qué hizo, qué esperaba y qué ocurrió en su lugar;
- qué producto y qué versión, como muestra la tabla siguiente, y su sistema operativo;
- si es un problema de un agente, qué CLI de agente y qué versión;
- las líneas de registro que muestren el problema, si las hay, tras quitar los tokens, las claves y demás datos privados. Facade Framework guarda sus registros en `framework/logs/` dentro de su Facade home, que es `~/.facade` salvo que `FACADE_HOME` indique otra carpeta.

| Producto | Dónde encontrar su versión |
| --- | --- |
| Facade Framework | `facade --version`, que muestra `facade <build>`. |
| Facade Extension | La versión de Facade Code en la vista Extensions (Extensiones) de VS Code |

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
rustfmt --edition 2024 --check crates/drivers/src/*/mod.rs
cargo clippy --workspace --all-targets -- -D warnings
scripts/test-all.sh               # en Windows, en PowerShell: scripts\test-all.ps1
```

`scripts/test-all.sh` ejecuta la suite de pruebas en un directorio temporal aislado. El script falla si falla una prueba, se escribe en el directorio personal aislado o la ejecución deja algún proceso activo. Consulte [Pruebas de Facade Framework](../../framework/quality/testing.md#commands) para ver otras comprobaciones, incluidas la compilación de cada commit y la prueba de estrés.

#### Añadir una CLI

Cree el controlador en `framework/crates/drivers/src/<cli>/`. La CLI se registra automáticamente durante la compilación.

1. Escriba las [reglas](../../framework/spec/interfaces/cli-rule-format.md) en `<cli>.json`. Use Rust solo para el comportamiento que no pueda describir en JSON.
2. Defina `Driver` en `mod.rs` e implemente allí `Program`, `Tools` y `Reading`. Puede separar `Tools` en `tools.rs`. Los únicos métodos que debe implementar son `Launch::prepare` y `Session::history`.
3. Elimine los datos privados de las grabaciones del terminal y guárdelas en `framework/crates/drivers/tests/cases/<cli>/`. Para cada CLI que se distribuya, incluya al menos una pantalla que se pueda reproducir en `input/`. De forma predeterminada, solo el valor `interaction` de `expect` indica que la CLI espera una entrada. Las pruebas también varían la disposición, los avisos y el estilo del texto.

Al reproducir las grabaciones, las pruebas comprueban por separado si la CLI espera una entrada y si la pantalla coincide con algún patrón de `controls`, `notices` o `lists`. En `dialogs/`, el valor de `hold` es el resultado esperado de ambas comprobaciones por defecto. Puede especificarlos por separado con `wait` y `controls`.

[Instrucciones completas, ejemplos y comandos de prueba (en inglés)](../../../CONTRIBUTING.md#adding-a-cli)

### Facade Extension

Instale Node 24, la versión que indica `extension/.nvmrc`.

```sh
cd extension/vscode
npm ci
npm run compile
npm test
node scripts/l10n.mjs check
npm run package
npm run test:package
npm run test:integration          # en Linux: xvfb-run -a npm run test:integration
```

`npm run package` toma los programas de Facade Framework de la versión que indica `facadeFrameworkVersion` en `extension/vscode/package.json`; si su cambio afecta a `framework/`, defina `FACADE_FRAMEWORK_PROGRAMS=source` para compilarlos a partir de esa carpeta. La suite de integración ejecuta el VS Code oficial que indica `VSCODE_EXECUTABLE`, con su propio perfil y CLI ficticias. Defina esa variable en Linux y Windows; en macOS, la instalación estándar es la predeterminada. [Pruebas de Facade Extension](../../extension/quality/testing.md#commands) ofrece los detalles.

### Documentación

Desde la raíz del repositorio, con Python 3.12, `python3 -B ci/check_docs.py` comprueba que cada enlace relativo de la documentación lleva a un archivo y que cada ID de regla que cita el código está definido. Un cambio solo en la documentación se valida con esta comprobación, no con las suites de pruebas del código, salvo que modifique una página que lee el código: las páginas de las API del daemon y del keeper en `docs/framework/spec/interfaces/`, que comprueban las pruebas de protocolo de Facade Framework, o `docs/process/ci-acceptance.md`, que debe ser igual a lo que imprime `python3 -B ci/acceptance.py table`. En Windows, ejecute el `python` de Python 3.12 en lugar de `python3`, y genere la tabla con `python -X utf8 -B ci/acceptance.py table`.

## Hacer un cambio

### Antes de empezar

- **El comportamiento parte de su especificación.** Abra primero una issue para debatir un cambio de comportamiento, o indique la regla que implementa. Facade Framework y Facade Extension especifican su comportamiento como reglas numeradas, como `NET-12` o `PICK-3`, en [docs/framework/](../../framework/README.md) y [docs/extension/](../../extension/README.md).
- **Las interfaces publicadas y los datos almacenados requieren primero la aprobación del propietario del repositorio.** Esto abarca los protocolos del daemon y del keeper, la base de datos, los ID y los archivos que guardan los productos, como indica la [revisión de compatibilidad](../../framework/islands/engineering.md#compatibility-contracts) (ENG-8).
- **Los archivos README requieren primero la aprobación del propietario**, antes de crear, editar, eliminar, traducir, renombrar o mover un README, como indica la regla [aprobación de los README](../../../AGENTS.md#readme-approval).
- **Es el propietario quien inicia las actualizaciones de dependencias.** Un cambio que necesite una dependencia nueva o distinta explica por qué e incluye el cambio de su archivo de bloqueo en el mismo commit (DEV-6).
- **Manténgalo simple.** Las revisiones aplican los [principios de producto](../../framework/islands/engineering.md#product-principles) del propietario: primero, haga excelente el flujo normal; añada complejidad solo ante una brecha de seguridad o una pérdida de datos en el flujo normal; construya la versión más simple y optimice solo después de que falle una prueba de estrés; no escriba código ni pruebas para un problema que nadie ha visto.

### Especificación, código y pruebas, juntos

- Cambie primero la regla que rige el comportamiento, luego las páginas que la citan y después el código. Los documentos se modifican en el mismo cambio que el código (ENG-10).
- En los comentarios del código, los nombres de las pruebas y los mensajes de commit, cite los ID de las reglas que un cambio implementa o modifica. Un ID publicado nunca se reutiliza.
- Las pruebas unitarias cambian junto con el código que cubren, y la corrección de un error que se ha manifestado va acompañada de una prueba que falla sin ella (ENG-17, DEV-21). Vuelva a ejecutar por separado una prueba que falla antes de sacar una conclusión (ENG-22).
- Facade Extension traduce en el mismo cambio todo texto que lee una persona. Consulte [Localización](#localización).

### Ramas e historial

Cree la rama a partir de `main` con el nombre `feature/<number>-<name>` y el siguiente número que no use ninguna rama local ni remota. `main` solo admite fusiones `--no-ff`, tras una revisión, de modo que cada pull request llega como un commit de fusión.

En Facade Framework y Facade Extension, una rama es una línea recta ([historial](../../framework/islands/engineering.md#history)):

- La rama es `main` seguida de un commit por cada isla que modifica: sin commits de fusión, sin commits de trabajo en curso y sin ningún `fixup!` pendiente cuando se fusiona (ENG-2). Una isla (island) es una parte del código con su propia interfaz, que figura en la arquitectura de cada producto ([Framework](../../framework/islands/architecture.md#islands), [Extension](../../extension/islands/architecture.md#islands)); un cambio en una isla es un commit.
- En `framework/`, cada commit compila y Cargo deja `Cargo.lock` tal como está (ENG-3). La CI compila cada commit de una pull request que modifica `framework/`.
- Para responder a una revisión, añada un commit `fixup! <title of the commit it fixes>` y haga squash de los fixups con `git rebase --autosquash <base>` antes de la fusión.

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
- La CI se ejecuta según las rutas que modifica una pull request: `Framework checks` para `framework/`; `Extension checks` para `extension/`, `framework/` y `docs/extension/`; `Extension Remote SSH` para el código de Facade Extension y de Facade Framework; y `CI acceptance shadow` para ambos productos, su documentación y `ci/`. Corrija lo que falle.
- Nada llega a `main` sin revisión. El propietario fusiona cada pull request y publica cada versión.

## Localización

- **Facade Extension** distribuye todo texto que lee una persona en inglés y en once idiomas, `zh-cn`, `zh-tw`, `pt-br`, `es`, `ru`, `de`, `ja`, `fr`, `ko`, `tr` y `pl`, en el mismo cambio que el código que lo muestra (DEV-18). Muestre un texto mediante `vscode.l10n.t` o una clave de manifiesto `%key%`, ejecute `node scripts/l10n.mjs export`, traduzca los textos nuevos en `extension/l10n/` y ejecute `node scripts/l10n.mjs check` (DEV-19). Facade Framework, Facade Extension, CLI, YOLO y los nombres de las CLI no se traducen (DEV-20).
- **Documentos del repositorio:** [docs/locales/](../README.md) contiene las traducciones del README, de esta guía y de la política de seguridad. Siguen a los archivos en inglés, que prevalecen cuando ambos difieren.

## Licencia

Al contribuir, acepta que sus contribuciones queden bajo la [licencia MIT](../../../LICENSE.txt) del proyecto. No hay ningún acuerdo de licencia de colaborador que firmar ni ningún sign-off que añadir.
