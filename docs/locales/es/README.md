<div align="center">

<img src="../../../extension/media/icon.png" alt="Facade Code" width="112">

# Facade Code

**El orquestador multiagente para VS Code.**

Ejecute la CLI de cada agente, edite código y revise los cambios en la misma ventana del IDE. Use sus propias cuentas y planes de suscripción, y permita que los agentes colaboren entre ventanas y máquinas.

[![Sitio web: facadecode.com](https://img.shields.io/badge/Sitio%20web-facadecode.com-335e78?style=flat)](https://facadecode.com)
[![VS Code Marketplace: instalar](https://img.shields.io/badge/VS%20Code%20Marketplace-instalar-335e78?style=flat)](https://marketplace.visualstudio.com/items?itemName=facade.facadecode)
[![Open VSX: instalar](https://img.shields.io/badge/Open%20VSX-instalar-335e78?style=flat)](https://open-vsx.org/extension/facade/facadecode)
[![Releases: descargar el IDE](https://img.shields.io/badge/Releases-descargar%20el%20IDE-335e78?style=flat)](https://github.com/y5ez3g/facadecode/releases)
[![Issues: reportar un error](https://img.shields.io/badge/Issues-reportar%20un%20error-335e78?style=flat)](https://github.com/y5ez3g/facadecode/issues)

[English](../../../README.md) · [简体中文](../zh-CN/README.md) · [繁體中文](../zh-TW/README.md) · [Português (Brasil)](../pt-BR/README.md) · **Español** · [Русский](../ru/README.md) · [Deutsch](../de/README.md) · [日本語](../ja/README.md) · [Bahasa Indonesia](../id/README.md) · [Français](../fr/README.md) · [한국어](../ko/README.md) · [Türkçe](../tr/README.md) · [Tiếng Việt](../vi/README.md) · [Polski](../pl/README.md)

<p>
  <a href="https://upstar.dev/t/editors/week/2026-11-09">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="https://upstar.dev/badge/y5ez3g/facadecode/award/editors-dark.svg">
      <img alt="Upstar: #4 Riser Of The Week in Editors &amp; IDEs, November 9–15, 2026" src="https://upstar.dev/badge/y5ez3g/facadecode/award/editors.svg" width="250" height="55">
    </picture>
  </a>
</p>

</div>

[![Vea la demostración de 2 minutos en facadecode.com](../../assets/readme/demo-poster.jpg)](https://facadecode.com)

## Instalación

```sh
code --install-extension facade.facadecode
```

También puede instalar **Facade Code** desde [VS Code Marketplace](https://marketplace.visualstudio.com/items?itemName=facade.facadecode) o [Open VSX](https://open-vsx.org/extension/facade/facadecode). Use la versión de escritorio de VS Code. Hay paquetes x64 y arm64 para macOS, Linux y Windows.

La extensión incluye Facade Framework. Instale la CLI en la máquina donde se ejecutará el agente e inicie sesión allí si la CLI lo requiere. Consulte los [tipos de CLI compatibles](../../../extension/README.md#supported-agent-clis).

> **Si la CLI lo admite, los agentes se ejecutan sin avisos de aprobación de forma predeterminada.** Desactive `yolo` en la máquina donde se ejecuta el agente para usar las solicitudes de aprobación y el entorno aislado de la CLI. Cada inicio o reanudación lee la configuración vigente. Consulte la [instalación de la extensión](../../../extension/README.md#install).

## Agent Panel

**Su código y sus agentes en la misma ventana.**

Facade Code ejecuta la CLI propia de cada agente en una pestaña de terminal junto a los archivos. El agente usa las herramientas y la cuenta de su CLI. El panel muestra los agentes en ejecución que administra Facade Code y que coinciden con el filtro actual.

- **Abra un terminal desde la tarjeta.** El agente sigue en ejecución al cerrar la pestaña. Al cerrar una pestaña fijada también se retira el Pin del agente en esa área de trabajo. Seleccione la tarjeta para volver a abrir el terminal.
- **Consulte el estado de cada agente.** Las tarjetas muestran actividad, solicitudes de atención, errores o la última entrada. Los detalles incluyen el nombre de la sesión o el título del terminal, la referencia del agente, la hora de inicio y la ubicación. Los agentes siguen en ejecución al recargar la ventana.
- **Elija una carpeta o un worktree.** Ejecute el agente en la carpeta que elija o cree un worktree de Git para mantener los cambios separados. Use **Pin** para volver a abrir el terminal del agente o intentar recuperar su sesión al volver a abrir el área de trabajo. Un Pin sin sesión guardada puede iniciar un agente nuevo con la entrada de CLI actual. Para continuar una sesión guardada, seleccione **Resume Agent...**. Consulte [cómo funcionan Pin y Resume](../../../extension/GUIDE.md#resume-and-pin).

## Agent Use

**Delegue tareas y haga que los agentes colaboren.**

Cuando una CLI compatible se conecta a las herramientas MCP de Facade, su agente puede iniciar otros agentes. Dentro de su ámbito de acceso también puede buscarlos, detenerlos, intercambiar mensajes, leer el terminal y enviar texto o pulsaciones de teclas.

- **Inicie agentes.** Pida a un agente que elija una CLI configurada, una máquina accesible y una carpeta o un worktree nuevo para otro agente, y que le asigne su primera tarea.
- **Envíe mensajes.** Facade Code pega el mensaje entero de una vez. Si hay texto sin enviar o una pregunta pendiente, espera a que el área de entrada quede libre. Si el mensaje no puede enviarse, informa del error. En el terminal puede usar `facade send` para enviar un mensaje y, si lo desea, esperar la respuesta asociada.
- **Ayude a un agente que está esperando.** Puede leer su terminal o escribir una respuesta. Si un agente secundario espera una entrada de tipo reconocido o permanece en estado de error durante 30 segundos, Facade Code avisa al agente que lo inició.

## Agent Mesh

**Haga que los agentes colaboren entre ventanas y máquinas.**

Las ventanas que comparten el directorio de Facade consultan los mismos registros de agentes de Framework. Para trabajar con agentes de otra máquina, conéctela desde **Administrar máquinas...**.

- **Trabaje entre ventanas.** El filtro predeterminado **Automático** muestra los agentes vinculados al área de trabajo actual. **Todos** muestra los agentes administrados que se ejecutan en máquinas accesibles. Con `yolo` activado, un agente puede actuar sobre los agentes a los que llega su instancia de Framework. Con `yolo` desactivado, solo puede acceder a los agentes de su propio árbol de creación.
- **Use un área de trabajo remota.** En una ventana de [VS Code Remote - SSH](https://code.visualstudio.com/docs/remote/ssh), la extensión del área de trabajo se ejecuta en el host SSH y usa sus archivos, herramientas y cuentas. Para acceder a otra máquina, establezca una conexión de Facade desde el host del área de trabajo. La otra máquina puede ejecutar Facade Framework y la CLI elegida sin necesitar VS Code. Consulte [cómo conectar una máquina](../../../extension/GUIDE.md#machines-and-remote-windows).
- **Coordine desde el móvil.** Conecte la aplicación móvil de Claude a una sesión de Claude Code en su ordenador mediante [Claude Code Remote Control](https://code.claude.com/docs/en/remote-control). Esa sesión puede coordinar a otros agentes mediante Facade Code e informar del progreso a su teléfono.

<sub>Remote Control requiere una versión compatible de Claude Code, un plan de suscripción válido e inicio de sesión con alcance completo. Consulte los [requisitos de configuración](https://code.claude.com/docs/en/remote-control#requirements).</sub>

## Facade Code IDE (Preview)

**Múltiples proyectos. Una sola ventana.**

Organice proyectos, worktrees de funcionalidades y equipos de agentes en una barra de área de trabajo dedicada. Cambie de proyecto con sus archivos y terminales relevantes, mientras los agentes continúan trabajando en segundo plano.

Descargue la versión previa del IDE: [macOS (Apple silicon, .dmg)](https://github.com/y5ez3g/facadecode/releases/download/facade/0.1.2/facade-code-0.1.2-darwin-arm64.dmg) · [Windows (x64, .exe)](https://github.com/y5ez3g/facadecode/releases/download/facade/0.1.2/facade-code-0.1.2-win32-x64-user-setup.exe) · [Linux (Ubuntu x64, .deb)](https://github.com/y5ez3g/facadecode/releases/download/facade/0.1.2/facade-code-0.1.2-linux-x64.deb) · [Todas las versiones](https://github.com/y5ez3g/facadecode/releases)

El IDE es una bifurcación (fork) de VS Code que se instala junto a su editor actual y no comparte nada con él: la configuración, las extensiones y el comando `facade` son totalmente independientes. Sus extensiones proceden de [Open VSX](https://open-vsx.org); unas pocas extensiones propietarias de Microsoft, como Remote Development y C/C++, solo se ejecutan en compilaciones oficiales de Microsoft. La arquitectura y las especificaciones se encuentran en [`docs/ide/`](../../ide/).

## Compilación desde el código fuente

- **Extensión:** Proporcione [`extension/AGENTS.md`](../../../extension/AGENTS.md) a su agente de programación para compilar el paquete.
- **IDE:** Proporcione [`docs/ide/RELEASE.md`](../../ide/release.md) a su agente de programación para compilar la aplicación.

Para conocer las pautas de contribución y la disciplina de ramas, consulte [`CONTRIBUTING.md`](CONTRIBUTING.md) y [`docs/ide/ENGINEERING.md`](../../ide/engineering.md).

## Comentarios y soporte

- **Errores e ideas**: [GitHub Issues](https://github.com/y5ez3g/facadecode/issues), o **Ayuda > Notificar problema** en el IDE.
- **Vulnerabilidades de seguridad**: Notifíquelas de forma privada de acuerdo con [`SECURITY.md`](SECURITY.md).

## Licencia

Licencia MIT. Consulte [`LICENSE.txt`](../../../LICENSE.txt). El IDE es un fork de VS Code y conserva el aviso MIT de VS Code en [`ide/LICENSE.txt`](../../../ide/LICENSE.txt).

<sub>Facade Code es un producto independiente y no está afiliado, respaldado ni patrocinado por los proveedores de las herramientas de terceros mostradas. Todas las marcas comerciales y logotipos de terceros pertenecen a sus respectivos propietarios.</sub>
