//! Interface language: English source strings with a Spanish table.
//!
//! Strings are written in English at the call site (`tr("Open")`), so a missing translation falls
//! back to readable English rather than a key. Search always matches both languages: entries keep
//! their English title as an alternate name.

use std::collections::HashMap;
use std::sync::OnceLock;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    En,
    Es,
}

static LANG: OnceLock<Lang> = OnceLock::new();
static TABLE: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();

pub fn init(setting: &str) {
    let lang = match setting.trim().to_ascii_lowercase().as_str() {
        "en" | "english" => Lang::En,
        "es" | "spanish" | "español" => Lang::Es,
        _ => {
            if crate::platform::locale::ui_language_is_spanish() {
                Lang::Es
            } else {
                Lang::En
            }
        }
    };
    let _ = LANG.set(lang);
}

pub fn lang() -> Lang {
    *LANG.get().unwrap_or(&Lang::En)
}

pub fn tr(english: &'static str) -> &'static str {
    if lang() == Lang::En {
        return english;
    }
    TABLE.get_or_init(|| ES.iter().copied().collect()).get(english).copied().unwrap_or(english)
}

/// `tr` for text that isn't a literal (labels produced by the calculator, for instance).
pub fn tr_owned(english: &str) -> String {
    if lang() == Lang::En {
        return english.to_string();
    }
    TABLE
        .get_or_init(|| ES.iter().copied().collect())
        .get(english)
        .map(|s| s.to_string())
        .unwrap_or_else(|| english.to_string())
}

/// `tr` for format strings with one `{}`.
pub fn tr1(english: &'static str, arg: &str) -> String {
    tr(english).replacen("{}", arg, 1)
}

static ES: &[(&str, &str)] = &[
    // Palette chrome
    ("Search for apps and commands…", "Busca apps y comandos…"),
    ("Search clipboard history…", "Busca en el historial del portapapeles…"),
    ("Search emoji & symbols…", "Busca emojis y símbolos…"),
    ("Search files…", "Busca archivos…"),
    ("Search open windows…", "Busca ventanas abiertas…"),
    ("Search snippets…", "Busca fragmentos…"),
    ("Search quicklinks…", "Busca enlaces rápidos…"),
    ("Actions", "Acciones"),
    ("Results", "Resultados"),
    ("Suggestions", "Sugerencias"),
    ("Favorites", "Favoritos"),
    ("Applications", "Aplicaciones"),
    ("Commands", "Comandos"),
    ("System Settings", "Configuración del sistema"),
    ("System", "Sistema"),
    ("Window Management", "Gestión de ventanas"),
    ("Quicklinks", "Enlaces rápidos"),
    ("Snippets", "Fragmentos"),
    ("Use \"{}\" with…", "Usar «{}» con…"),
    ("No results", "Sin resultados"),
    ("Nothing copied yet", "Aún no has copiado nada"),
    ("No open windows", "No hay ventanas abiertas"),
    ("Indexing files…", "Indexando archivos…"),
    ("Type to search your files", "Escribe para buscar tus archivos"),
    ("Pinned", "Fijados"),
    ("Today", "Hoy"),
    ("Yesterday", "Ayer"),
    ("This Week", "Esta semana"),
    ("Older", "Anteriores"),
    ("Frequently Used", "Usados con frecuencia"),
    // Kinds
    ("Application", "Aplicación"),
    ("Command", "Comando"),
    ("System Setting", "Configuración"),
    ("Quicklink", "Enlace rápido"),
    ("Snippet", "Fragmento"),
    ("Window", "Ventana"),
    ("Folder", "Carpeta"),
    ("File", "Archivo"),
    ("Calculator", "Calculadora"),
    // Actions
    ("Open", "Abrir"),
    ("Open Application", "Abrir aplicación"),
    ("Run as Administrator", "Ejecutar como administrador"),
    ("Show in File Explorer", "Mostrar en el Explorador"),
    ("Copy Path", "Copiar ruta"),
    ("Copy Name", "Copiar nombre"),
    ("Copy", "Copiar"),
    ("Copy Answer", "Copiar resultado"),
    ("Paste Answer", "Pegar resultado"),
    ("Paste", "Pegar"),
    ("Paste to {}", "Pegar en {}"),
    ("Copy to Clipboard", "Copiar al portapapeles"),
    ("Pin", "Fijar"),
    ("Unpin", "Desfijar"),
    ("Delete", "Eliminar"),
    ("Delete All Unpinned", "Eliminar todo lo no fijado"),
    ("Add to Favorites", "Añadir a favoritos"),
    ("Remove from Favorites", "Quitar de favoritos"),
    ("Reset Ranking", "Restablecer ranking"),
    ("Run", "Ejecutar"),
    ("Run Command", "Ejecutar comando"),
    ("Switch to Window", "Cambiar a la ventana"),
    ("Close Window", "Cerrar ventana"),
    ("Open Link", "Abrir enlace"),
    ("Copy Link", "Copiar enlace"),
    ("Open Quicklink", "Abrir enlace rápido"),
    ("Paste Snippet", "Pegar fragmento"),
    ("Copy Snippet", "Copiar fragmento"),
    ("Paste Emoji", "Pegar emoji"),
    ("Copy Emoji", "Copiar emoji"),
    ("Back", "Atrás"),
    ("Confirm", "Confirmar"),
    ("Cancel", "Cancelar"),
    ("Press Enter again to confirm", "Pulsa Intro otra vez para confirmar"),
    // Built-in commands
    ("Clipboard History", "Historial del portapapeles"),
    ("Emoji & Symbols", "Emojis y símbolos"),
    ("Search Files", "Buscar archivos"),
    ("Switch Windows", "Cambiar de ventana"),
    ("Search Snippets", "Buscar fragmentos"),
    ("Search Quicklinks", "Buscar enlaces rápidos"),
    ("Tinycast Settings", "Configuración de Tinycast"),
    ("Reload Settings", "Recargar configuración"),
    ("Toggle Launch at Login", "Activar/desactivar inicio con Windows"),
    ("About Tinycast", "Acerca de Tinycast"),
    ("Quit Tinycast", "Salir de Tinycast"),
    ("Reindex Apps and Files", "Reindexar apps y archivos"),
    ("Clear Clipboard History", "Borrar historial del portapapeles"),
    // System actions
    ("Lock Screen", "Bloquear pantalla"),
    ("Sleep", "Suspender"),
    ("Hibernate", "Hibernar"),
    ("Restart", "Reiniciar"),
    ("Shut Down", "Apagar"),
    ("Sign Out", "Cerrar sesión"),
    ("Empty Recycle Bin", "Vaciar papelera de reciclaje"),
    ("Open Recycle Bin", "Abrir papelera de reciclaje"),
    ("Toggle System Appearance", "Cambiar tema claro/oscuro"),
    ("Toggle Mute", "Silenciar/activar sonido"),
    ("Volume Up", "Subir volumen"),
    ("Volume Down", "Bajar volumen"),
    ("Toggle Microphone Mute", "Silenciar/activar micrófono"),
    ("Play/Pause Media", "Reproducir/pausar"),
    ("Next Track", "Siguiente pista"),
    ("Previous Track", "Pista anterior"),
    ("Show Desktop", "Mostrar escritorio"),
    ("Open Task Manager", "Abrir Administrador de tareas"),
    ("Restart File Explorer", "Reiniciar el Explorador de archivos"),
    ("Take Screenshot", "Hacer captura de pantalla"),
    ("Turn Off Display", "Apagar pantalla"),
    ("Toggle Hidden Files", "Mostrar/ocultar archivos ocultos"),
    ("Open Windows Settings", "Abrir Configuración de Windows"),
    ("Open Terminal", "Abrir Terminal"),
    ("Open Control Panel", "Abrir Panel de control"),
    ("Recycle Bin Emptied", "Papelera vaciada"),
    ("Recycle Bin Is Already Empty", "La papelera ya está vacía"),
    ("Dark Appearance", "Tema oscuro"),
    ("Light Appearance", "Tema claro"),
    ("Hidden Files Shown", "Archivos ocultos visibles"),
    ("Hidden Files Hidden", "Archivos ocultos ocultos"),
    ("Microphone Muted", "Micrófono silenciado"),
    ("Microphone Unmuted", "Micrófono activado"),
    ("Launch at Login On", "Inicio con Windows activado"),
    ("Launch at Login Off", "Inicio con Windows desactivado"),
    ("Settings Reloaded", "Configuración recargada"),
    ("Copied to Clipboard", "Copiado al portapapeles"),
    ("Clipboard History Cleared", "Historial borrado"),
    ("Reindexing…", "Reindexando…"),
    ("Settings file error", "Error en el archivo de configuración"),
    ("Some shortcuts could not be registered: {}", "No se pudieron registrar algunos atajos: {}"),
    // System settings pages
    ("Display", "Pantalla"),
    ("Sound", "Sonido"),
    ("Notifications", "Notificaciones"),
    ("Focus", "Concentración"),
    ("Power & Battery", "Energía y batería"),
    ("Storage", "Almacenamiento"),
    ("Multitasking", "Multitarea"),
    ("Clipboard", "Portapapeles"),
    ("About", "Información"),
    ("Bluetooth & Devices", "Bluetooth y dispositivos"),
    ("Printers & Scanners", "Impresoras y escáneres"),
    ("Mouse", "Mouse"),
    ("Touchpad", "Panel táctil"),
    ("Network & Internet", "Red e Internet"),
    ("Wi-Fi", "Wi-Fi"),
    ("VPN", "VPN"),
    ("Personalization", "Personalización"),
    ("Background", "Fondo"),
    ("Colors", "Colores"),
    ("Themes", "Temas"),
    ("Lock Screen Settings", "Pantalla de bloqueo"),
    ("Taskbar", "Barra de tareas"),
    ("Start", "Inicio"),
    ("Installed Apps", "Aplicaciones instaladas"),
    ("Default Apps", "Aplicaciones predeterminadas"),
    ("Startup Apps", "Aplicaciones de arranque"),
    ("Accounts", "Cuentas"),
    ("Sign-in Options", "Opciones de inicio de sesión"),
    ("Date & Time", "Fecha y hora"),
    ("Language & Region", "Idioma y región"),
    ("Typing", "Escritura"),
    ("Gaming", "Juegos"),
    ("Accessibility", "Accesibilidad"),
    ("Privacy & Security", "Privacidad y seguridad"),
    ("Windows Security", "Seguridad de Windows"),
    ("Windows Update", "Windows Update"),
    ("Night Light", "Luz nocturna"),
    ("Microphone Privacy", "Privacidad del micrófono"),
    ("Camera Privacy", "Privacidad de la cámara"),
    ("Location", "Ubicación"),
    ("Apps for Websites", "Aplicaciones para sitios web"),
    ("Optional Features", "Características opcionales"),
    ("Backup", "Copia de seguridad"),
    ("Recovery", "Recuperación"),
    ("Activation", "Activación"),
    ("Troubleshoot", "Solucionar problemas"),
    ("Developer Settings", "Para programadores"),
    ("Mobile Devices", "Dispositivos móviles"),
    ("Proxy", "Proxy"),
    ("Ethernet", "Ethernet"),
    ("Mobile Hotspot", "Zona con cobertura inalámbrica móvil"),
    ("Airplane Mode", "Modo avión"),
    ("Fonts", "Fuentes"),
    ("Keyboard", "Teclado"),
    ("Speech", "Voz"),
    ("Email & Accounts", "Correo electrónico y cuentas"),
    ("Your Info", "Tu información"),
    ("Family", "Familia"),
    ("Text Size", "Tamaño del texto"),
    ("Color Filters", "Filtros de color"),
    ("Narrator", "Narrador"),
    ("Magnifier", "Lupa"),
    ("Power Options", "Opciones de energía"),
    // Bottom bar / hints
    ("Open Clipboard History", "Abrir historial"),
    ("Search with Google", "Buscar en Google"),
    ("Search \"{}\" on Google", "Buscar «{}» en Google"),
    ("Exchange rates from {}", "Tipos de cambio del {}"),
    ("Settings file", "Archivo de configuración"),
    ("Tinycast is running. Press {} to open it.", "Tinycast se está ejecutando. Pulsa {} para abrirlo."),
    ("Characters", "Caracteres"),
    ("Words", "Palabras"),
    ("Lines", "Líneas"),
    ("Source", "Origen"),
    ("Copied", "Copiado"),
    ("Type", "Tipo"),
    ("Text", "Texto"),
    ("Image", "Imagen"),
    ("Files", "Archivos"),
    ("Link", "Enlace"),
    ("Color", "Color"),
    ("Dimensions", "Dimensiones"),
    ("Path", "Ruta"),
    ("Modified", "Modificado"),
    ("Size", "Tamaño"),
    ("Open Settings File", "Abrir archivo de configuración"),
    ("Quit", "Salir"),
    ("Open Tinycast", "Abrir Tinycast"),
    ("Launch at Login", "Iniciar con Windows"),
    ("Smileys & Emotion", "Caras y emociones"),
    ("People & Body", "Personas y cuerpo"),
    ("Animals & Nature", "Animales y naturaleza"),
    ("Food & Drink", "Comida y bebida"),
    ("Travel & Places", "Viajes y lugares"),
    ("Activities", "Actividades"),
    ("Objects", "Objetos"),
    ("Symbols", "Símbolos"),
    ("Flags", "Banderas"),
    ("Restart Required", "Se requiere reiniciar"),
    ("Moved to Top", "Movido arriba"),
    ("now", "ahora"),
    ("Extensions", "Extensiones"),
    ("Import Raycast Extensions", "Importar extensiones de Raycast"),
    ("Configure Extension", "Configurar extensión"),
    ("Configure Command", "Configurar comando"),
    ("Uninstall Extension", "Desinstalar extensión"),
    ("Open Extension", "Abrir extensión"),
    ("Save", "Guardar"),
    ("Save and Open", "Guardar y abrir"),
    ("Open Command", "Abrir comando"),
    ("Browse…", "Examinar…"),
    ("Imported {} extensions", "Se importaron {} extensiones"),
    ("No Raycast extensions found", "No se encontraron extensiones de Raycast"),
    ("Node.js is needed to run Raycast extensions. Install it from nodejs.org.", "Hace falta Node.js para ejecutar extensiones de Raycast. Instálalo desde nodejs.org."),
    ("The extension stopped unexpectedly.", "La extensión se detuvo inesperadamente."),
    ("Extension error", "Error de la extensión"),
    ("Required", "Obligatorio"),
    ("Search…", "Buscar…"),
    ("Loading…", "Cargando…"),
    ("Copy Error", "Copiar error"),
    ("Use Answer as Query", "Usar resultado como búsqueda"),
    ("Expression", "Expresión"),
    ("Result", "Resultado"),
    ("Kilometers", "Kilómetros"),
    ("Miles", "Millas"),
    ("Meters", "Metros"),
    ("Centimeters", "Centímetros"),
    ("Feet", "Pies"),
    ("Inches", "Pulgadas"),
    ("Kilograms", "Kilogramos"),
    ("Grams", "Gramos"),
    ("Pounds", "Libras"),
    ("Liters", "Litros"),
    ("Hours", "Horas"),
    ("Minutes", "Minutos"),
    ("Seconds", "Segundos"),
    ("Days", "Días"),
    ("Percent", "Porcentaje"),
];
