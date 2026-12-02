# Política de seguridad

> Esta es una traducción de [SECURITY.md](../../../SECURITY.md). Si ambos difieren, prevalece el archivo en inglés.

Esta política indica qué se considera una vulnerabilidad de seguridad en Facade Code, cómo notificarla y qué ocurre después de notificarla. Los tres productos de Facade Code, Facade Framework, Facade Extension y Facade IDE, se desarrollan en abierto en [github.com/y5ez3g/facadecode](https://github.com/y5ez3g/facadecode).

**Por favor, no notifique las vulnerabilidades de seguridad mediante issues ni pull requests públicas.** Notifíquelas de forma privada, como indica [Notificar una vulnerabilidad](#notificar-una-vulnerabilidad).

## Alcance

Esta política abarca los productos de Facade Code tal como este repositorio los compila y publica:

- Facade Framework: los programas `facade` y `facade-mcp`, los servicios que ejecutan y sus scripts de instalación;
- Facade Extension: la extensión del área de trabajo y su Window Component (Componente de ventana de Facade Code), en VS Code Marketplace, Open VSX y GitHub Releases;
- Facade IDE, incluido el código de VS Code que distribuye;
- los workflows que los compilan, firman y publican, y el espejo de versiones que sirve `facadecode.com/install.sh`, `facadecode.com/install.ps1`, `facadecode.com/facade-framework-version.txt` y los archivos bajo `facadecode.com/releases/`.

El resto del sitio facadecode.com queda fuera del alcance.

Notifique cualquier cosa que permita a alguien hacer lo que, según las especificaciones de los productos, no puede hacer, empezando por el [modelo de seguridad](../../framework/spec/security.md) de Facade Framework. Por ejemplo:

- otro usuario del sistema operativo accede a sus servicios de Facade, al socket o al pipe de estos, o a los archivos de ejecución de sus agentes;
- un agente, un Guest u otro cliente MCP actúa con la identidad de otro agente, o llega a agentes fuera de su árbol de creación mediante las herramientas de Facade mientras YOLO está desactivado;
- un token de ejecución u otra credencial se conserva o se muestra donde el modelo de seguridad dice que nunca está, como el almacén, las notas de inicio o los registros;
- `facade machine` añade o elimina una línea de `authorized_keys` que no es de Facade;
- el panel de Facade Extension muestra palabras procedentes de una CLI, un agente o una carpeta como HTML o como enlace de comando en lugar de texto sin formato, o carga algo que no sean sus propios archivos empaquetados;
- Facade Extension envía datos fuera de su máquina por una vía distinta de Facade Framework;
- un archivo publicado difiere del que compiló y comprobó el workflow de publicación.

Lo siguiente es diseño documentado, no vulnerabilidades, como explican las secciones [Lo que no se hace](../../framework/spec/security.md#not-done) y [Por qué funciona así](../../framework/spec/security.md#why-it-works-this-way) del modelo de seguridad:

- **YOLO, activado de forma predeterminada.** Los agentes se ejecutan sin los avisos de aprobación de sus CLI, y cualquier agente puede encontrar a todos los agentes gestionados a los que Facade Code puede llegar, enviarles mensajes, detenerlos, leerlos y escribir en ellos. Así es como los agentes trabajan juntos. Desactive `yolo` en el `facade.json` de su Facade home para conservar las aprobaciones y el sandbox propios de cada CLI, y para limitar cada agente a su propio árbol de creación.
- **YOLO desactivado no es un sandbox.** Limita las herramientas de Facade. Una CLI que puede ejecutar comandos puede seguir ejecutando `facade`, que actúa en su nombre.
- **Código que se ejecuta como su usuario del sistema operativo.** El usuario del sistema operativo es el límite: cualquier proceso que se ejecute como usted puede abrir los servicios de Facade y leer sus archivos de ejecución.
- **Máquinas conectadas.** Las máquinas que conecta confían entre sí tan plenamente como lo hacen sus inicios de sesión SSH, y la clave que instala `facade machine add` permite un inicio de sesión completo.
- **Software de terceros.** Las CLI de agentes como Claude Code y Codex, VS Code, otras extensiones y las dependencias son responsabilidad de sus proveedores: notifique al proveedor cualquier problema que tengan. Notifíquelo aquí cuando Facade Code lo haga explotable o distribuya una versión afectada.

Las debilidades conocidas pero aún sin decidir figuran en la sección [Incoherencias y cuestiones abiertas](../../framework/spec/security.md#inconsistencies-and-open-questions) del modelo de seguridad, como los tokens de ejecución en las líneas de comandos. Notifique alguna de ellas cuando pueda mostrar más de lo que allí figura.

## Versiones con soporte

Las correcciones de seguridad llegan en una nueva versión de cada producto afectado. Solo la última versión estable tiene soporte; una Pre-release de GitHub es una versión candidata para pruebas.

| Producto | Con soporte | Dónde se publica |
| --- | --- | --- |
| Facade Framework | la última versión estable | [GitHub Releases](https://github.com/y5ez3g/facadecode/releases), también mediante su script de instalación |
| Facade Extension | la última versión estable | VS Code Marketplace, Open VSX y GitHub Releases |
| Facade IDE (versión previa) | la última versión estable | GitHub Releases |

Cada paquete de Facade Extension incluye la versión de Facade Framework que indica su manifiesto, de modo que los usuarios de Facade Extension reciben una corrección de Facade Framework en una nueva versión de Facade Extension.

## Notificar una vulnerabilidad

Notifíquela de forma privada a través de GitHub: abra el [formulario de informe de vulnerabilidades](https://github.com/y5ez3g/facadecode/security/advisories/new) del repositorio o elija **Report a vulnerability** en su página de [avisos de seguridad](https://github.com/y5ez3g/facadecode/security/advisories). Solo usted, el propietario del repositorio y las personas a las que este pida ayuda pueden leer el informe.

Incluya lo que pueda de lo siguiente:

- el producto y la versión, que se encuentran como muestra [Errores e ideas](CONTRIBUTING.md#errores-e-ideas), y su sistema operativo;
- qué puede hacer un atacante y qué necesita antes, como acceso a su máquina o a su cuenta del sistema operativo;
- cómo reproducirla, de la forma más breve posible, con una prueba de concepto si la tiene;
- la configuración de la que depende, como si YOLO está activado, qué CLI de agentes se ejecutan y qué máquinas están conectadas;
- en el caso de una dependencia vulnerable o de código de VS Code, qué versión lo distribuye y cómo llega Facade Code hasta él.

No incluya tokens ni claves reales ni datos de otras personas.

## Qué ocurre después

1. **Recibirá una primera respuesta** en el informe, en un plazo de 7 días. Si para entonces no ha recibido nada, vuelva a comentar en el informe; si eso sigue sin respuesta, abra una issue que indique que un informe espera respuesta, y no incluya en ella ningún detalle de la vulnerabilidad.
2. **El propietario evalúa el informe** con usted: si se trata de una vulnerabilidad, qué gravedad tiene y a qué versiones afecta. Si no es una vulnerabilidad, se le explica por qué.
3. **La corrección se prepara en privado** y se publica en una nueva versión de cada producto afectado. El objetivo es publicar una versión en un plazo de 90 días desde su informe.
4. **La corrección y el aviso de seguridad se publican juntos**, una vez que una versión incluye la corrección. Consulte [Divulgación y avisos de seguridad](#divulgación-y-avisos-de-seguridad).

## Divulgación y avisos de seguridad

Facade Code sigue la divulgación coordinada: por favor, mantenga la vulnerabilidad en privado hasta que se publique su aviso de seguridad. Si ninguna versión la corrige en un plazo de 90 días desde su informe, el propietario acuerda con usted una fecha de publicación.

El aviso de seguridad indica las versiones afectadas y las corregidas y, cuando corresponda, un ID de CVE, que el propietario solicita a GitHub, una autoridad de numeración de CVE. Los avisos publicados están en la página de [avisos de seguridad](https://github.com/y5ez3g/facadecode/security/advisories) del repositorio, y las notas de la versión enumeran primero las correcciones de seguridad.

## Protección legal

Si investiga y notifica una vulnerabilidad de buena fe conforme a esta política, el propietario no emprenderá acciones legales contra usted por ello. Actuar de buena fe significa que usted:

- solo hace pruebas en máquinas, cuentas y agentes que le pertenecen, o que tiene permiso para usar;
- realiza sus experimentos en un Facade home temporal, nunca contra agentes, máquinas o datos de otras personas;
- se detiene una vez demostrada la vulnerabilidad, y no conserva nada de lo que haya encontrado que no sea suyo;
- mantiene la vulnerabilidad en privado hasta que se publique su aviso de seguridad o llegue la fecha acordada.

## Créditos

El aviso de seguridad le menciona como autor del informe, salvo que pida que no se le nombre.
