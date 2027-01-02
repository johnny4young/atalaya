//! Every word the app shows, with its languages side by side so none can be left out.
use crate::{Ci, Column, Item, Kind, Severity, Since, StackRef};

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Lang {
    #[default]
    En,
    Es,
}

macro_rules! words {
    ($($name:ident: $en:expr, $es:expr;)*) => {
        impl Lang {
            $(pub fn $name(self) -> &'static str {
                match self { Lang::En => $en, Lang::Es => $es }
            })*
        }
    };
}

/// `{}` is the number; each language gives its singular and its plural.
macro_rules! counted {
    ($($name:ident: [$en:literal, $en_many:literal], [$es:literal, $es_many:literal];)*) => {
        impl Lang {
            $(pub fn $name(self, n: usize) -> String {
                match (self, n) {
                    (Lang::En, 1) => format!($en, n),
                    (Lang::En, _) => format!($en_many, n),
                    (Lang::Es, 1) => format!($es, n),
                    (Lang::Es, _) => format!($es_many, n),
                }
            })*
        }
    };
}

words! {
    code: "EN", "ES";
    name: "English", "Español";
    // Header
    period: "Period", "Periodo";
    language: "Language", "Idioma";
    resize: "Resize the board", "Cambiar el alto del tablero";
    change_theme: "Change theme", "Cambiar tema";
    space: "Space", "Espacio";
    today: "Today", "Hoy";
    yesterday: "Yesterday", "Ayer";
    // Menu of macOS
    check_updates: "Check for Updates…", "Buscar actualizaciones…";
    hide_app: "Hide Atalaya", "Ocultar Atalaya";
    hide_others: "Hide Others", "Ocultar otros";
    show_all: "Show All", "Mostrar todo";
    quit: "Quit Atalaya", "Salir de Atalaya";
    window: "Window", "Ventana";
    minimize: "Minimize", "Minimizar";
    zoom: "Zoom", "Zoom";
    edit: "Edit", "Edición";
    undo: "Undo", "Deshacer";
    redo: "Redo", "Rehacer";
    cut: "Cut", "Cortar";
    paste: "Paste", "Pegar";
    select_all: "Select All", "Seleccionar todo";
    view: "View", "Visualización";
    go: "Go", "Ir";
    // Commands
    commands: "Commands", "Comandos";
    search_commands: "Search commands", "Buscar comandos";
    no_commands: "Nothing matches", "Nada coincide";
    action: "Action", "Acción";
    tab: "Tab", "Pestaña";
    // Notifications
    notifications: "Notifications", "Notificaciones";
    notifications_enabled_title: "Notifications enabled", "Notificaciones activadas";
    notifications_enabled_body: "Atalaya will alert you when checks fail or critical/high security alerts appear in the background.",
        "Atalaya te avisará cuando fallen checks o aparezcan alertas de seguridad críticas o altas en segundo plano.";
    notice_main_failing: "main is failing", "main está fallando";
    notice_pr_failing: "PR checks failed", "Falló el CI del PR";
    notice_summary_title: "New failures and alerts", "Nuevas fallas y alertas";
    // Tray
    menu_bar: "Menu bar badge", "Ícono en la barra de menú";
    system_tray: "System tray icon", "Ícono en la bandeja";
    open_app: "Open Atalaya", "Abrir Atalaya";
    refresh_now: "Refresh now", "Actualizar ahora";
    tray_unavailable: "System tray is not available", "La bandeja del sistema no está disponible";
    tray_loading: "Checking repositories…", "Revisando repositorios…";
    tray_not_configured: "No repositories selected", "Sin repositorios seleccionados";
    // Connection
    refresh: "Refresh", "Actualizar";
    offline: "No connection", "Sin conexión";
    limited: "GitHub asked for a pause", "GitHub pidió una pausa";
    sso: "SSO required", "Requiere SSO";
    sso_help: "Authorize SSO for your gh session (gh auth refresh -h github.com) or in GitHub token settings",
        "Autoriza SSO en tu sesión de gh (gh auth refresh -h github.com) o en los ajustes de tokens en GitHub";
    trouble: "Could not refresh", "No se pudo actualizar";
    connect: "Connect GitHub", "Conectar GitHub";
    install_gh: "Install GitHub CLI", "Instala GitHub CLI";
    update_gh: "Update GitHub CLI", "Actualiza GitHub CLI";
    paste_in_terminal: "Paste this in a terminal. The board goes on by itself when it is done.",
        "Pega esto en una terminal. El tablero sigue solo cuando termine.";
    install_from_page: "Get the installer. The board goes on by itself when it is done.",
        "Descarga el instalador. El tablero sigue solo cuando termine.";
    open_page: "Open cli.github.com", "Abrir cli.github.com";
    copy_command: "Copy command", "Copiar comando";
    command_copied: "Command copied", "Comando copiado";
    install_version: "Copy the command that installs it", "Copiar el comando que la instala";
    download_version: "Copy the command that downloads it", "Copiar el comando que la descarga";
    log_in: "Log in with GitHub", "Entrar con GitHub";
    asking_code: "Asking GitHub for a code…", "Pidiendo un código a GitHub…";
    type_code: "Type this code in GitHub", "Escribe este código en GitHub";
    copy_code: "Copy code and open GitHub", "Copiar código y abrir GitHub";
    code_copied: "Code copied", "Código copiado";
    waiting: "Waiting for GitHub…", "Esperando a GitHub…";
    // Repos
    choose_repos: "Choose repos", "Elegir repos";
    search_repos: "Search repos", "Buscar repos";
    loading: "Loading…", "Cargando…";
    no_repos: "No repos", "Ningún repo";
    new_one: "New", "Nuevo";
    private: "Private", "Privado";
    // Board
    projects: "Projects", "Proyectos";
    project: "Project", "Proyecto";
    status: "Status", "Estado";
    history: "History", "Histórico";
    last_commit: "Last commit", "Último commit";
    // The same in two lines
    last: "Last", "Último";
    commit: "commit", "commit";
    sort_by: "Sort by", "Ordenar por";
    all: "All", "Todos";
    no_warnings: "No warnings", "Sin avisos";
    ci_running: "CI running", "CI corriendo";
    // What the first number of a column counts, then its other parts
    now: "now", "hay";
    opened_in_period: "new", "nuevos";
    closed_in_it: "closed", "cerrados";
    standing: "state", "estado";
    since_release: "since", "desde";
    failing: "failing", "con fallas";
    to_check: "to check", "por atender";
    main_failing: "main is failing", "main está fallando";
    asleep: "Asleep", "Dormido";
    // Explanations of a cell
    last_visit: "Your last visit", "Tu última visita";
    last_24_hours: "Last 24 hours", "Últimas 24 horas";
    no_failing_checks: "No failing checks", "Sin CI fallando";
    no_overlaps: "no overlapping PRs", "sin PRs que se crucen";
    no_old_issues: "no issues over 30 days", "sin issues de +30 días";
    no_alerts: "no security alerts", "sin alertas de seguridad";
    security_off: "Security alerts are off", "Alertas de seguridad apagadas";
    alerts_hidden: "Security alerts not visible", "Alertas de seguridad no visibles";
    alerts_incomplete: "Incomplete security alerts", "Alertas de seguridad incompletas";
    not_read: "Not read yet", "Aún sin leer";
    not_checked: "not checked", "no se revisan";
    no_changes: "no changes", "sin cambios";
    also_in_issues: "Also counted in Issues", "También cuentan en Issues";
    no_releases: "No releases yet", "Aún no hay releases";
    worth_releasing: "With features or fixes to release", "Con features o fixes por publicar";
    release_due: "It usually gets a release sooner", "Suele publicarse más seguido";
    // Explanations of a column
    about_project: "Click a name to see its history", "Haz clic en un nombre para ver su histórico";
    about_status: "What needs a look, the most urgent first",
        "Lo que hay que mirar, primero lo más urgente";
    status_bad: "main or a PR is failing", "main o un PR está fallando";
    status_attention:
        "Security alerts, PRs that change the same files, features or fixes to release, issues over 30 days, or 14 days without commits",
        "Alertas de seguridad, PRs que cambian los mismos archivos, features o fixes por publicar, issues de +30 días o 14 días sin commits";
    status_good: "No warnings. There can still be open issues",
        "Sin avisos. Puede haber issues abiertos";
    about_prs: "Open pull requests", "Pull requests abiertos";
    closed_has_merged: "Closed includes merged", "Cerrados incluye los mergeados";
    no_checks: "No checks", "Sin CI";
    about_issues: "Open issues, bugs included", "Issues abiertos, con los bugs incluidos";
    old_is_warning: "Over 30 days they become a warning", "Con más de 30 días pasan a ser aviso";
    about_bugs: "Open issues with the bug label", "Issues abiertos con la etiqueta bug";
    about_commits: "Commits in the main branch", "Commits en la rama principal";
    about_merged: "Merged PRs", "PRs mergeados";
    also_closed: "They also count as closed in PRs", "También cuentan como cerrados en PRs";
    about_unreleased: "Commits in the main branch after the latest release",
        "Commits en la rama principal después del último release";
    amber_release: "Features or fixes to release, once the usual time of the project went by, if it is known",
        "Features o fixes por publicar, pasado el tiempo usual del proyecto, si se conoce";
    dash_release: "–: no release known", "–: ningún release conocido";
    about_last_commit: "Time since the last commit in the main branch",
        "Tiempo desde el último commit en la rama principal";
    asleep_is_warning: "Over 14 days it becomes a warning", "Con más de 14 días pasa a ser aviso";
    // Panel
    close: "Close", "Cerrar";
    nothing_here: "Nothing here", "Nada por aquí";
    fresh: "New", "Nuevos";
    earlier: "Earlier", "Anteriores";
    on_their_own: "On their own", "Sueltos";
    failing_prs: "Failing PRs", "PRs fallando";
    overlapping_prs: "Overlapping PRs", "PRs que se cruzan";
    merge_order: "suggested merge order", "orden sugerido de merge";
    security: "Security", "Seguridad";
    no_fix: "no fixed version", "sin versión corregida";
    several_fixes: "several fixed versions", "varias versiones corregidas";
    partly_fixed: "partly fixed", "arreglo parcial";
    alerts_off: "Alerts are off", "Alertas apagadas";
    ready_to_merge: "Ready to merge", "Listo para merge";
    merged_unchecked: "Merged with unchecked boxes", "Mergeado con casillas sin marcar";
    shared: "Collaborations", "Colaboraciones";
    mine_elsewhere: "Mine in other repos", "Lo mío en otros repos";
    closed_in_period: "Closed in this period", "Cerrados en el periodo";
    closed_unmerged: "Closed without merging", "Cerrados sin merge";
    copy_list: "Copy list", "Copiar lista";
    list_copied: "List copied", "Lista copiada";
    // Reading
    author: "Author", "Autor";
    date_word: "Date", "Fecha";
    comments: "Comments", "Comentarios";
    failing_checks: "Failing checks", "CI fallando";
    description: "Description", "Descripción";
    changed_files_heading: "Changed files", "Archivos cambiados";
    resolved: "resolved", "resuelto";
    outdated: "outdated", "desactualizado";
    published: "published", "publicado";
    merged: "merged", "mergeado";
    closed: "closed", "cerrado";
    opened: "opened", "abierto";
    previous: "Previous", "Anterior";
    next: "Next", "Siguiente";
    expand: "Expand", "Ampliar";
    shrink: "Shrink", "Reducir";
    copy: "Copy", "Copiar";
    copy_content: "Copy content", "Copiar contenido";
    copy_link: "Copy link", "Copiar enlace";
    content_copied: "Content copied", "Contenido copiado";
    link_copied: "Link copied", "Enlace copiado";
    comment_copied: "Comment copied", "Comentario copiado";
    no_description: "No description", "Sin descripción";
    not_stored: "Its text is not stored", "Su texto no está guardado";
    files: "Files", "Archivos";
    no_diff: "No text changes to show", "Sin cambios de texto para mostrar";
    shares_files: "Shares files with other PRs", "Comparte archivos con otros PRs";
    merge_before: "merge first", "mergear antes";
    merge_after: "merge after", "mergear después";
    left_unchecked: "Left unchecked when merged", "Sin marcar al mergear";
    note: "Note", "Nota";
    tip: "Tip", "Consejo";
    important: "Important", "Importante";
    warning: "Warning", "Advertencia";
    caution: "Caution", "Cuidado";
    // Pictures
    zoom_in: "Zoom in", "Acercar";
    zoom_out: "Zoom out", "Alejar";
    fit: "Fit", "Ajustar";
    old_issues: "Issues older than 30 days", "Issues con más de 30 días";
}

counted! {
    more_repos: ["{} more", "{} more"], ["{} más", "{} más"];
    new_repos: ["{} new", "{} new"], ["{} nuevo", "{} nuevos"];
    reading_repos: ["Reading {} repo…", "Reading {} repos…"], ["Leyendo {} repo…", "Leyendo {} repos…"];
    repos: ["{} repo", "{} repos"], ["{} repo", "{} repos"];
    prs_failing: ["{} PR failing", "{} PRs failing"], ["{} PR fallando", "{} PRs fallando"];
    high_alerts: ["{} high alert", "{} high alerts"], ["{} alerta alta", "{} alertas altas"];
    alerts: ["{} alert", "{} alerts"], ["{} alerta", "{} alertas"];
    prs_overlap: ["{} PR overlaps", "{} PRs overlap"], ["{} PR se cruza", "{} PRs se cruzan"];
    unreleased: ["{} unreleased", "{} unreleased"], ["{} sin publicar", "{} sin publicar"];
    issues_over_30_days: ["{} issue over 30 days", "{} issues over 30 days"],
        ["{} issue de +30 días", "{} issues de +30 días"];
    more: ["and {} more", "and {} more"], ["y {} más", "y {} más"];
    warnings: ["{} warning", "{} warnings"], ["{} aviso", "{} avisos"];
    repos_failing: ["{} project failing", "{} projects failing"],
        ["{} proyecto con fallas", "{} proyectos con fallas"];
    repos_to_check: ["{} project to check", "{} projects to check"],
        ["{} proyecto por atender", "{} proyectos por atender"];
    open_prs: ["{} open PR", "{} open PRs"], ["{} PR abierto", "{} PRs abiertos"];
    open_issues: ["{} open issue", "{} open issues"], ["{} issue abierto", "{} issues abiertos"];
    open_bugs: ["{} open bug", "{} open bugs"], ["{} bug abierto", "{} bugs abiertos"];
    commits: ["{} commit", "{} commits"], ["{} commit", "{} commits"];
    commits_unreleased: ["{} commit unreleased", "{} commits unreleased"],
        ["{} commit sin publicar", "{} commits sin publicar"];
    came_in: ["{} new", "{} new"], ["{} nuevo", "{} nuevos"];
    got_merged: ["{} merged", "{} merged"], ["{} mergeado", "{} mergeados"];
    got_closed: ["{} closed", "{} closed"], ["{} cerrado", "{} cerrados"];
    got_dropped: ["{} closed without merging", "{} closed without merging"],
        ["{} cerrado sin merge", "{} cerrados sin merge"];
    are_bugs: ["{} is a bug", "{} are bugs"], ["{} es un bug", "{} son bugs"];
    batch: ["batch of {}", "batch of {}"], ["tanda de {}", "tanda de {}"];
    changed_files: ["{} file", "{} files"], ["{} archivo", "{} archivos"];
    prs_merged: ["{} PR merged", "{} PRs merged"], ["{} PR mergeado", "{} PRs mergeados"];
    issues_closed: ["{} issue closed", "{} issues closed"], ["{} issue cerrado", "{} issues cerrados"];
    picture: ["Picture {}", "Picture {}"], ["Imagen {}", "Imagen {}"];
    days: ["{} day", "{} days"], ["{} día", "{} días"];
    notice_main_count: ["{} failing main branch", "{} failing main branches"],
        ["{} rama main fallando", "{} ramas main fallando"];
    notice_pr_count: ["{} failing PR", "{} failing PRs"], ["{} PR fallando", "{} PRs fallando"];
    notice_alert_count: ["{} security alert", "{} security alerts"],
        ["{} alerta de seguridad", "{} alertas de seguridad"];
}

/// Labels GitHub creates by default, in the order lists show them.
const LABELS: [&str; 4] = ["bug", "enhancement", "documentation", "dependencies"];

impl Lang {
    pub const ALL: [Lang; 2] = [Lang::En, Lang::Es];

    /// The first supported language of a list like `es-CO`, or English.
    pub fn preferred(locales: impl IntoIterator<Item = String>) -> Self {
        let known = |l: String| {
            Lang::ALL
                .into_iter()
                .find(|lang| l.get(..2).is_some_and(|code| code.eq_ignore_ascii_case(lang.code())))
        };
        locales.into_iter().find_map(known).unwrap_or_default()
    }

    pub fn other(self) -> Self {
        if self == Lang::En { Lang::Es } else { Lang::En }
    }

    pub fn column(self, column: Column) -> &'static str {
        match (column, self) {
            (Column::Prs, _) => "PRs",
            (Column::Issues, _) => "Issues",
            (Column::Bugs, _) => "Bugs",
            (Column::Commits, _) => "Commits",
            (Column::Merged, Lang::En) => "Merged",
            (Column::Merged, Lang::Es) => "Mergeados",
            (Column::Unreleased, Lang::En) => "Unreleased",
            (Column::Unreleased, Lang::Es) => "Sin publicar",
        }
    }

    /// What the big number of a column counts.
    pub fn counts(self, column: Column) -> &'static str {
        match column {
            Column::Commits | Column::Merged => self.opened_in_period(),
            _ => self.now(),
        }
    }

    pub fn since(self, since: Since) -> &'static str {
        let (en, es) = match since {
            Since::LastVisit => ("Last visit", "Última visita"),
            Since::Today => ("Today", "Hoy"),
            Since::Day => ("24 h", "24 h"),
            Since::ThisWeek => ("This week", "Esta semana"),
            Since::LastWeek => ("Last week", "Semana pasada"),
            Since::ThisMonth => ("This month", "Este mes"),
            Since::LastMonth => ("Last month", "Mes anterior"),
        };
        if self == Lang::En { en } else { es }
    }

    pub fn severity(self, severity: Severity) -> &'static str {
        match (severity, self) {
            (Severity::Critical, Lang::En) => "critical",
            (Severity::Critical, Lang::Es) => "crítica",
            (Severity::High, Lang::En) => "high",
            (Severity::High, Lang::Es) => "alta",
            (Severity::Moderate, Lang::En) => "moderate",
            (Severity::Moderate, Lang::Es) => "media",
            (Severity::Low, Lang::En) => "low",
            (Severity::Low, Lang::Es) => "baja",
        }
    }

    /// What the small numbers of a column mean.
    pub fn moves(self, closes: bool) -> String {
        let new = format!("+ {}", self.opened_in_period());
        if closes { format!("{new}, − {}", self.closed_in_it()) } else { new }
    }

    pub(crate) fn since_moment(self, moment: &str) -> String {
        match self {
            Lang::En => format!("Since {moment}"),
            Lang::Es => format!("Desde {moment}"),
        }
    }

    pub fn latest_release(self, version: &str, day: &str) -> String {
        match self {
            Lang::En => format!("Latest release: {version}, {day}"),
            Lang::Es => format!("Último release: {version}, {day}"),
        }
    }

    pub fn updated_at(self, hour: &str) -> String {
        match self {
            Lang::En => format!("Updated at {hour}"),
            Lang::Es => format!("Actualizado a las {hour}"),
        }
    }

    pub fn gh_too_old(self, at: &str, (major, minor): (u32, u32)) -> String {
        match self {
            Lang::En => format!("{at} is too old: you need {major}.{minor} or later."),
            Lang::Es => {
                format!("{at} es muy viejo: necesitas la {major}.{minor} o posterior.")
            }
        }
    }

    pub fn fixed_in(self, version: &str) -> String {
        match self {
            Lang::En => format!("fixed in {version}"),
            Lang::Es => format!("se arregla en {version}"),
        }
    }

    pub fn partly_fixed_in(self, version: &str) -> String {
        match self {
            Lang::En => format!("partly fixed in {version}"),
            Lang::Es => format!("arreglo parcial en {version}"),
        }
    }

    pub fn already_fixed_in(self, place: &str) -> String {
        match self {
            Lang::En => format!("already fixed in {place}"),
            Lang::Es => format!("ya se arregló en {place}"),
        }
    }

    pub fn failed(self, check: &str) -> String {
        match self {
            Lang::En => format!("{check} failed"),
            Lang::Es => format!("Falló {check}"),
        }
    }

    pub fn ago(self, span: &str) -> String {
        match self {
            Lang::En => format!("{span} ago"),
            Lang::Es => format!("hace {span}"),
        }
    }

    pub fn was_open(self, span: &str) -> String {
        match self {
            Lang::En => format!("open for {span}"),
            Lang::Es => format!("estuvo abierto {span}"),
        }
    }

    /// Two weeks side by side, each as PRs merged and issues closed.
    pub fn week(self, now: (usize, usize), before: (usize, usize)) -> String {
        let done = format!("{}, {}", self.prs_merged(now.0), self.issues_closed(now.1));
        match self {
            Lang::En => format!("{done} (a week before: {} and {})", before.0, before.1),
            Lang::Es => format!("{done} (una semana antes: {} y {})", before.0, before.1),
        }
    }

    pub fn of(self, n: usize, total: usize) -> String {
        match self {
            Lang::En => format!("{n} of {total}"),
            Lang::Es => format!("{n} de {total}"),
        }
    }

    pub fn stack_position(self, stack: StackRef) -> String {
        let StackRef { position, size, .. } = stack;
        match self {
            Lang::En => format!("Stack {position} of {size}"),
            Lang::Es => format!("Stack {position} de {size}"),
        }
    }

    pub fn changed_files_of(self, shown: usize, total: usize) -> String {
        match self {
            Lang::En => format!("{shown} of {total} files"),
            Lang::Es => format!("{shown} de {total} archivos"),
        }
    }

    pub fn alerts_of(self, shown: usize, total: usize) -> String {
        match self {
            Lang::En => format!("{shown} of {total} alerts"),
            Lang::Es => format!("{shown} de {total} alertas"),
        }
    }

    pub fn alerts_showing(self, shown: usize, total: usize) -> String {
        match self {
            Lang::En => format!("Showing {shown} of {total} open alerts"),
            Lang::Es => format!("Mostrando {shown} de {total} alertas abiertas"),
        }
    }

    pub fn with(self, what: &str) -> String {
        match self {
            Lang::En => format!("with {what}"),
            Lang::Es => format!("con {what}"),
        }
    }

    /// What an item is and how it stands.
    pub fn state(self, item: &Item) -> &'static str {
        let (en, es) = match item.kind {
            Kind::Commit => ("Commit", "Commit"),
            Kind::Release => ("Release", "Release"),
            Kind::Issue if item.closed.is_some() => ("Closed issue", "Issue cerrado"),
            Kind::Issue => ("Open issue", "Issue abierto"),
            Kind::Pr if item.merged => ("Merged PR", "PR mergeado"),
            Kind::Pr if item.closed.is_some() => ("Closed PR", "PR cerrado"),
            Kind::Pr => return self.standing_of(item.ci, item.conflict),
        };
        if self == Lang::En { en } else { es }
    }

    pub fn standing_of(self, ci: Option<Ci>, conflict: bool) -> &'static str {
        let (en, es) = match ci {
            Some(Ci::Failure) => ("CI failed", "CI falló"),
            _ if conflict => ("Conflicts with main", "Conflicto con main"),
            Some(Ci::Pending) => ("CI running", "CI corriendo"),
            Some(Ci::Cancelled) => ("CI cancelled", "CI cancelado"),
            Some(Ci::Success) => ("CI passed", "CI en verde"),
            None => ("Open PR", "PR abierto"),
        };
        if self == Lang::En { en } else { es }
    }

    /// Where an issue goes inside a batch: its place in the order and its heading.
    pub(crate) fn label_group(self, labels: &[String]) -> (usize, &'static str) {
        let at = LABELS.iter().position(|k| labels.iter().any(|l| l == k)).unwrap_or(LABELS.len());
        let names = match self {
            Lang::En => ["Bugs", "Enhancements", "Documentation", "Dependencies", "Other"],
            Lang::Es => ["Bugs", "Mejoras", "Documentación", "Dependencias", "Otros"],
        };
        (at, names[at])
    }

    pub(crate) fn date(self, weekday: usize, day: i8, month: usize) -> String {
        const DAYS: [[&str; 7]; 2] = [
            ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"],
            ["lun", "mar", "mié", "jue", "vie", "sáb", "dom"],
        ];
        const MONTHS: [[&str; 12]; 2] = [
            ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"],
            ["ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sep", "oct", "nov", "dic"],
        ];
        let (days, months) = (DAYS[self as usize], MONTHS[self as usize]);
        match self {
            Lang::En => format!("{} {} {day}", days[weekday], months[month]),
            Lang::Es => format!("{} {day} {}", days[weekday], months[month]),
        }
    }
}
