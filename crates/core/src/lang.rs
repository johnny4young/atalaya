//! Every word the app shows, with its languages side by side so none can be left out.
use crate::{Ci, Column, Item, Kind, Severity};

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
    language: "Language", "Idioma";
    change_theme: "Change theme", "Cambiar tema";
    space: "Space", "Espacio";
    last_visit: "Last visit", "Última visita";
    today: "Today", "Hoy";
    yesterday: "Yesterday", "Ayer";
    last_week: "Last week", "Última semana";
    // Board
    projects: "Projects", "Proyectos";
    project: "Project", "Proyecto";
    status: "Status", "Estado";
    history: "History", "Histórico";
    last_commit: "Last commit", "Último commit";
    sort_by: "Sort by", "Ordenar por";
    all: "All", "Todos";
    up_to_date: "Up to date", "Al día";
    ci_running: "CI running", "CI corriendo";
    failing: "failing", "con fallas";
    to_check: "to check", "por atender";
    main_failing: "main is failing", "main está fallando";
    asleep: "Asleep", "Dormido";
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
    alerts_off: "Alerts are off", "Alertas apagadas";
    ready_to_merge: "Ready to merge", "Listo para merge";
    merged_unchecked: "Merged with unchecked boxes", "Mergeado con casillas sin marcar";
    this_week: "This week", "Esta semana";
    copy_list: "Copy list", "Copiar lista";
    list_copied: "List copied", "Lista copiada";
    // Reading
    author: "Author", "Autor";
    date_word: "Date", "Fecha";
    comments: "Comments", "Comentarios";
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
    repos: ["{} repo", "{} repos"], ["{} repo", "{} repos"];
    prs_failing: ["{} PR failing", "{} PRs failing"], ["{} PR fallando", "{} PRs fallando"];
    high_alerts: ["{} high alert", "{} high alerts"], ["{} alerta alta", "{} alertas altas"];
    alerts: ["{} alert", "{} alerts"], ["{} alerta", "{} alertas"];
    prs_overlap: ["{} PR overlaps", "{} PRs overlap"], ["{} PR se cruza", "{} PRs se cruzan"];
    unreleased: ["{} unreleased", "{} unreleased"], ["{} sin publicar", "{} sin publicar"];
    issues_over_30_days: ["{} issue over 30 days", "{} issues over 30 days"],
        ["{} issue de hace +30 días", "{} issues de hace +30 días"];
    more: ["and {} more", "and {} more"], ["y {} más", "y {} más"];
    batch: ["batch of {}", "batch of {}"], ["tanda de {}", "tanda de {}"];
    changed_files: ["{} file", "{} files"], ["{} archivo", "{} archivos"];
    prs_merged: ["{} PR merged", "{} PRs merged"], ["{} PR mergeado", "{} PRs mergeados"];
    issues_closed: ["{} issue closed", "{} issues closed"], ["{} issue cerrado", "{} issues cerrados"];
    picture: ["Picture {}", "Picture {}"], ["Imagen {}", "Imagen {}"];
    days: ["{} day", "{} days"], ["{} día", "{} días"];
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
            (Column::Done, Lang::En) => "Done",
            (Column::Done, Lang::Es) => "Terminado",
            (Column::Unreleased, Lang::En) => "Unreleased",
            (Column::Unreleased, Lang::Es) => "Sin publicar",
        }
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

    pub fn fixed_in(self, version: &str) -> String {
        match self {
            Lang::En => format!("fixed in {version}"),
            Lang::Es => format!("se arregla en {version}"),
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
            Lang::En => format!("{done} (before: {} and {})", before.0, before.1),
            Lang::Es => format!("{done} (antes: {} y {})", before.0, before.1),
        }
    }

    pub fn of(self, n: usize, total: usize) -> String {
        match self {
            Lang::En => format!("{n} of {total}"),
            Lang::Es => format!("{n} de {total}"),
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
            Kind::Pr => match item.ci {
                Some(Ci::Failure) => ("CI failed", "CI falló"),
                _ if item.conflict => ("Conflicts with main", "Conflicto con main"),
                Some(Ci::Pending) => ("CI running", "CI corriendo"),
                Some(Ci::Cancelled) => ("CI cancelled", "CI cancelado"),
                Some(Ci::Success) => ("CI passed", "CI en verde"),
                None => ("Open PR", "PR abierto"),
            },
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
