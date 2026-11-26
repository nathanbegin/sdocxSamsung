//! Interface graphique: entrée à gauche, sortie à droite.
//!
//! La conversion elle-même est faite en relançant ce même exécutable en mode ligne de commande
//! (avec des arguments), puis en lisant ses journaux pour afficher les avertissements et erreurs.

use std::{
    io::Read,
    path::{Path, PathBuf},
    process::{Command, ExitCode, Stdio},
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::Instant,
};

use eframe::egui::{self, Color32, RichText};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Level {
    Info,
    Warn,
    Error,
}

struct LogLine {
    level: Level,
    text: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Status {
    Pending,
    Running,
    Done,
    Failed,
}

#[derive(Clone)]
struct LayerInfo {
    index: usize, // 1-based
    name: String,
    objects: usize,
    keep: bool,
}

struct Job {
    layers: Vec<LayerInfo>,
    input: PathBuf,
    output: PathBuf,
    in_size: u64,
    status: Status,
    log: Vec<LogLine>,
    info: Option<String>,
    out_size: Option<u64>,
    secs: f32,
}

impl Job {
    fn count(&self, level: Level) -> usize {
        self.log.iter().filter(|l| l.level == level).count()
    }
}

#[derive(Clone)]
struct Options {
    split: Split,
    pen: f32,
    marker: f32,
    white_background: bool,
    hide_layers: Vec<usize>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Split {
    Single,
    Auto,
    Portrait,
    Landscape,
}

impl Split {
    fn label(self) -> &'static str {
        match self {
            Split::Single => "Une seule longue page",
            Split::Auto => "Suivre les pages des PDF intégrés",
            Split::Portrait => "Pages A4 portrait",
            Split::Landscape => "Pages A4 paysage",
        }
    }
}

enum Msg {
    Started(usize),
    Finished(usize, Status, Vec<LogLine>, Option<String>, f32),
    AllDone,
    Layers(PathBuf, Vec<LayerInfo>),
}

struct App {
    jobs: Vec<Job>,
    selected: Option<usize>,
    opts: Options,
    out_dir: Option<PathBuf>,
    show_details: bool,
    busy: bool,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
}

pub fn run() -> ExitCode {
    let native = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1000.0, 640.0])
            .with_min_inner_size([760.0, 440.0])
            .with_drag_and_drop(true)
            .with_title("Samsung Notes — PDF vectoriel"),
        ..Default::default()
    };

    let res = eframe::run_native(
        "Samsung Notes — PDF vectoriel",
        native,
        Box::new(|cc| {
            cc.egui_ctx.set_visuals(visuals());
            let mut app = App::new();
            // Préchargement (utile pour les tests): SDOCX_GUI_OPEN="a.sdocx;b.sdocx"
            if let Ok(v) = std::env::var("SDOCX_GUI_OPEN") {
                app.add_files(v.split(';').filter(|s| !s.is_empty()).map(PathBuf::from));
                app.start(&cc.egui_ctx);
            }
            Ok(Box::new(app))
        }),
    );

    if res.is_ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

const ACCENT: Color32 = Color32::from_rgb(86, 156, 255);
const OK: Color32 = Color32::from_rgb(98, 200, 130);
const WARN: Color32 = Color32::from_rgb(240, 180, 70);
const ERR: Color32 = Color32::from_rgb(240, 100, 100);

fn visuals() -> egui::Visuals {
    let mut v = egui::Visuals::dark();
    v.panel_fill = Color32::from_rgb(24, 26, 31);
    v.window_fill = Color32::from_rgb(30, 33, 39);
    v.selection.bg_fill = Color32::from_rgb(40, 80, 150);
    v.widgets.noninteractive.corner_radius = 8.0.into();
    v.widgets.inactive.corner_radius = 8.0.into();
    v.widgets.hovered.corner_radius = 8.0.into();
    v.widgets.active.corner_radius = 8.0.into();
    v
}

impl App {
    fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            jobs: vec![],
            selected: None,
            opts: Options { split: Split::Single, pen: 1.0, marker: 1.0, white_background: true, hide_layers: vec![] },
            out_dir: None,
            show_details: false,
            busy: false,
            tx,
            rx,
        }
    }

    fn output_for(&self, input: &Path) -> PathBuf {
        let name = input.with_extension("pdf");
        match &self.out_dir {
            Some(d) => d.join(name.file_name().unwrap_or_default()),
            None => name,
        }
    }

    fn add_files(&mut self, paths: impl IntoIterator<Item = PathBuf>) {
        for p in paths {
            if self.jobs.iter().any(|j| j.input == p) {
                continue;
            }
            let in_size = dir_or_file_size(&p);
            let output = self.output_for(&p);
            {
                let (tx, ctx_p) = (self.tx.clone(), p.clone());
                thread::spawn(move || {
                    let layers = list_layers(&ctx_p);
                    let _ = tx.send(Msg::Layers(ctx_p, layers));
                });
            }
            self.jobs.push(Job {
                layers: vec![],
                input: p,
                output,
                in_size,
                status: Status::Pending,
                log: vec![],
                info: None,
                out_size: None,
                secs: 0.0,
            });
        }
        if self.selected.is_none() && !self.jobs.is_empty() {
            self.selected = Some(0);
        }
    }

    fn start(&mut self, ctx: &egui::Context) {
        if self.busy {
            return;
        }
        for j in &mut self.jobs {
            j.output = match &self.out_dir {
                Some(d) => d.join(j.input.with_extension("pdf").file_name().unwrap_or_default()),
                None => j.input.with_extension("pdf"),
            };
            j.status = Status::Pending;
            j.log.clear();
            j.info = None;
            j.out_size = None;
        }
        self.busy = true;

        let todo: Vec<(usize, PathBuf, PathBuf, Vec<usize>)> = self
            .jobs
            .iter()
            .enumerate()
            .map(|(i, j)| {
                let hide = j.layers.iter().filter(|l| !l.keep).map(|l| l.index).collect();
                (i, j.input.clone(), j.output.clone(), hide)
            })
            .collect();
        let opts = self.opts.clone();
        let tx = self.tx.clone();
        let ctx = ctx.clone();

        thread::spawn(move || {
            for (i, input, output, hide) in todo {
                let mut opts = opts.clone();
                opts.hide_layers = hide;
                let _ = tx.send(Msg::Started(i));
                ctx.request_repaint();
                let t0 = Instant::now();
                let (status, log, info) = convert_one(&input, &output, &opts);
                let _ = tx.send(Msg::Finished(i, status, log, info, t0.elapsed().as_secs_f32()));
                ctx.request_repaint();
            }
            let _ = tx.send(Msg::AllDone);
            ctx.request_repaint();
        });
    }

    fn poll(&mut self) {
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Started(i) => self.jobs[i].status = Status::Running,
                Msg::Finished(i, st, log, info, secs) => {
                    let j = &mut self.jobs[i];
                    j.status = st;
                    j.log = log;
                    j.info = info;
                    j.secs = secs;
                    j.out_size = std::fs::metadata(&j.output).ok().map(|m| m.len());
                }
                Msg::AllDone => self.busy = false,
                Msg::Layers(path, layers) => {
                    if let Some(j) = self.jobs.iter_mut().find(|j| j.input == path) {
                        j.layers = layers;
                    }
                }
            }
        }
    }
}

fn dir_or_file_size(p: &Path) -> u64 {
    std::fs::metadata(p).map(|m| m.len()).unwrap_or(0)
}

fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c == '\u{1b}' {
            for n in it.by_ref() {
                if n.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Lit une ligne du format `HH:MM:SS.mmm LEVEL [cible] message`.
fn parse_line(line: &str) -> Option<(Level, Option<&'static str>, String)> {
    let mut parts = line.splitn(3, ' ');
    let _time = parts.next()?;
    let level = match parts.next()? {
        "WARN" => Level::Warn,
        "ERROR" => Level::Error,
        "INFO" | "DEBUG" | "TRACE" => Level::Info,
        _ => return None,
    };
    let rest = parts.next()?;
    let (_, msg) = rest.split_once("] ")?;
    let tag = if line.contains(" TRACE ") || line.contains(" DEBUG ") { Some("detail") } else { None };
    Some((level, tag, msg.to_string()))
}

/// Asks the engine (this same executable) for the document's layers.
fn list_layers(input: &Path) -> Vec<LayerInfo> {
    let Ok(exe) = std::env::current_exe() else { return vec![] };
    let mut cmd = Command::new(exe);
    cmd.arg("--list-layers").arg(input).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let Ok(out) = cmd.output() else { return vec![] };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| {
            let mut f = l.splitn(5, '\t');
            if f.next()? != "LAYER" {
                return None;
            }
            let index: usize = f.next()?.parse().ok()?;
            let visible = f.next()? == "1";
            let objects: usize = f.next()?.parse().ok()?;
            let name = f.next().unwrap_or("").trim();
            let name = if name.is_empty() { format!("Calque {index}") } else { name.to_string() };
            Some(LayerInfo { index, name, objects, keep: visible })
        })
        .collect()
}

fn convert_one(input: &Path, output: &Path, o: &Options) -> (Status, Vec<LogLine>, Option<String>) {
    let exe = match std::env::current_exe() {
        Ok(e) => e,
        Err(e) => {
            return (Status::Failed, vec![LogLine { level: Level::Error, text: e.to_string() }], None);
        }
    };

    let mut cmd = Command::new(exe);
    match o.split {
        Split::Single => {}
        Split::Auto => {
            cmd.arg("--auto-split");
        }
        Split::Portrait => {
            cmd.args(["--basic-split", "iso-portrait"]);
        }
        Split::Landscape => {
            cmd.args(["--basic-split", "iso-landscape"]);
        }
    }
    if o.white_background {
        cmd.arg("--white-background");
    }
    if !o.hide_layers.is_empty() {
        let csv: Vec<String> = o.hide_layers.iter().map(|n| n.to_string()).collect();
        cmd.arg("--hide-layers").arg(csv.join(","));
    }
    cmd.args(["--pen-width-multiplier", &o.pen.to_string()])
        .args(["--marker-width-multiplier", &o.marker.to_string()])
        .arg(input)
        .arg(output)
        .env("NO_COLOR", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            return (
                Status::Failed,
                vec![LogLine { level: Level::Error, text: format!("Impossible de lancer la conversion : {e}") }],
                None,
            );
        }
    };

    let mut err = String::new();
    if let Some(mut s) = child.stderr.take() {
        let mut buf = vec![];
        let _ = s.read_to_end(&mut buf);
        err = String::from_utf8_lossy(&buf).into_owned();
    }
    let ok = child.wait().map(|s| s.success()).unwrap_or(false);

    let mut log = vec![];
    let mut info = None;
    let mut in_error_block = false;
    for raw in err.lines() {
        let line = strip_ansi(raw);
        if line.trim().is_empty() || line.starts_with("This is sdocx2pdf") {
            continue;
        }
        if let Some((level, tag, text)) = parse_line(&line) {
            if text.starts_with("Opened ") && info.is_none() {
                info = Some(text.clone());
            }
            if tag.is_some() {
                log.push(LogLine { level: Level::Info, text: format!("\u{0}{text}") });
            } else {
                log.push(LogLine { level, text });
            }
        } else if line.starts_with("Encountered an error") || line.starts_with("Got this error") {
            in_error_block = true;
            log.push(LogLine { level: Level::Error, text: line });
        } else if in_error_block || !ok {
            log.push(LogLine { level: Level::Error, text: line.trim().to_string() });
        } else {
            log.push(LogLine { level: Level::Info, text: line });
        }
    }

    if !ok && log.iter().any(|l| l.text.contains("Could not find EOCD") || l.text.contains("Tried opening as both")) {
        log.insert(0, LogLine {
            level: Level::Error,
            text: "Ce fichier n'est pas un document Samsung Notes (.sdocx) valide ou il est corrompu.".into(),
        });
    }
    let status = if ok && output.exists() { Status::Done } else { Status::Failed };
    if status == Status::Failed && log.iter().all(|l| l.level != Level::Error) {
        log.push(LogLine { level: Level::Error, text: "La conversion a échoué sans message.".into() });
    }
    (status, log, info)
}

fn human(n: u64) -> String {
    if n >= 1 << 20 {
        format!("{:.1} Mo", n as f64 / (1 << 20) as f64)
    } else {
        format!("{:.0} Ko", (n as f64 / 1024.0).max(1.0))
    }
}

fn card(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(Color32::from_rgb(33, 36, 43))
        .corner_radius(10.0)
        .inner_margin(12.0)
        .show(ui, add);
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll();

        let dropped: Vec<PathBuf> =
            ctx.input(|i| i.raw.dropped_files.iter().filter_map(|f| f.path.clone()).collect());
        if !dropped.is_empty() && !self.busy {
            self.add_files(dropped);
        }

        egui::TopBottomPanel::top("top").show(ctx, |ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.heading(RichText::new("Samsung Notes — PDF vectoriel").color(ACCENT));
            });
            ui.add_space(6.0);
        });

        egui::TopBottomPanel::bottom("bottom").show(ctx, |ui| {
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                egui::ComboBox::from_id_salt("split")
                    .selected_text(self.opts.split.label())
                    .show_ui(ui, |ui| {
                        for s in [Split::Single, Split::Auto, Split::Portrait, Split::Landscape] {
                            ui.selectable_value(&mut self.opts.split, s, s.label());
                        }
                    });
                ui.checkbox(&mut self.opts.white_background, "Fond blanc");
                ui.label("Stylos ×");
                ui.add(egui::DragValue::new(&mut self.opts.pen).range(0.01..=10.0).speed(0.05));
                ui.label("Marqueur ×");
                ui.add(egui::DragValue::new(&mut self.opts.marker).range(0.01..=10.0).speed(0.05));
                ui.separator();
                if ui.button("Dossier de sortie…").clicked()
                    && let Some(d) = rfd::FileDialog::new().pick_folder()
                {
                    self.out_dir = Some(d);
                }
                match &self.out_dir {
                    Some(d) => {
                        ui.label(d.display().to_string());
                        if ui.small_button("✖").on_hover_text("Même dossier que l'entrée").clicked() {
                            self.out_dir = None;
                        }
                    }
                    None => {
                        ui.weak("(à côté du fichier d'origine)");
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let label = if self.busy { "Conversion…" } else { "Convertir" };
                    let btn = egui::Button::new(RichText::new(label).size(16.0).strong())
                        .fill(Color32::from_rgb(40, 100, 200))
                        .min_size(egui::vec2(140.0, 34.0));
                    if ui.add_enabled(!self.busy && !self.jobs.is_empty(), btn).clicked() {
                        self.start(ctx);
                    }
                });
            });
            ui.add_space(8.0);
        });

        egui::SidePanel::left("input")
            .resizable(true)
            .default_width(380.0)
            .width_range(260.0..=600.0)
            .show(ctx, |ui| self.input_panel(ui));

        egui::CentralPanel::default().show(ctx, |ui| self.output_panel(ui));
    }
}

impl App {
    fn input_panel(&mut self, ui: &mut egui::Ui) {
        ui.add_space(8.0);
        ui.label(RichText::new("ENTRÉE").small().strong().weak());
        ui.add_space(4.0);

        let hovering = ui.ctx().input(|i| !i.raw.hovered_files.is_empty());
        egui::Frame::new()
            .stroke(egui::Stroke::new(
                2.0_f32,
                if hovering { ACCENT } else { Color32::from_rgb(70, 75, 88) },
            ))
            .corner_radius(10.0)
            .inner_margin(16.0)
            .show(ui, |ui| {
                ui.vertical_centered(|ui| {
                    ui.label("Dépose des fichiers .sdocx ici");
                    if ui.add_enabled(!self.busy, egui::Button::new("Choisir des fichiers…")).clicked()
                        && let Some(files) = rfd::FileDialog::new()
                            .add_filter("Samsung Notes", &["sdocx"])
                            .pick_files()
                    {
                        self.add_files(files);
                    }
                });
            });
        ui.add_space(8.0);

        let mut remove = None;
        egui::ScrollArea::vertical().show(ui, |ui| {
            for (i, j) in self.jobs.iter().enumerate() {
                let sel = self.selected == Some(i);
                let (icon, col) = match j.status {
                    Status::Pending => ("•", Color32::GRAY),
                    Status::Running => ("⏳", ACCENT),
                    Status::Done if j.count(Level::Warn) > 0 => ("⚠", WARN),
                    Status::Done => ("✔", OK),
                    Status::Failed => ("✖", ERR),
                };
                let resp = egui::Frame::new()
                    .fill(if sel { Color32::from_rgb(42, 52, 74) } else { Color32::from_rgb(33, 36, 43) })
                    .corner_radius(8.0)
                    .inner_margin(8.0)
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(icon).color(col).size(16.0));
                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new(
                                        j.input.file_name().unwrap_or_default().to_string_lossy(),
                                    )
                                    .strong(),
                                );
                                ui.weak(human(j.in_size));
                            });
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if !self.busy && ui.small_button("✖").clicked() {
                                    remove = Some(i);
                                }
                            });
                        });
                    })
                    .response
                    .interact(egui::Sense::click());
                if resp.clicked() {
                    self.selected = Some(i);
                }
                ui.add_space(4.0);
            }
        });

        if let Some(sel) = self.selected
            && let Some(j) = self.jobs.get_mut(sel)
            && !j.layers.is_empty()
        {
            ui.separator();
            ui.label(RichText::new("CALQUES").small().strong().weak());
            for l in &mut j.layers {
                ui.add_enabled(
                    !self.busy,
                    egui::Checkbox::new(&mut l.keep, format!("{}  ({} objets)", l.name, l.objects)),
                );
            }
        }

        if let Some(i) = remove {
            self.jobs.remove(i);
            self.selected = if self.jobs.is_empty() { None } else { Some(i.min(self.jobs.len() - 1)) };
        }
    }

    fn output_panel(&mut self, ui: &mut egui::Ui) {
        ui.add_space(8.0);
        ui.label(RichText::new("SORTIE").small().strong().weak());
        ui.add_space(4.0);

        let Some(j) = self.selected.and_then(|i| self.jobs.get(i)) else {
            ui.add_space(60.0);
            ui.vertical_centered(|ui| {
                ui.weak("Le PDF et le rapport de conversion apparaîtront ici.");
            });
            return;
        };

        let (warns, errs) = (j.count(Level::Warn), j.count(Level::Error));
        let (txt, col) = match j.status {
            Status::Pending => ("En attente".to_string(), Color32::GRAY),
            Status::Running => ("Conversion en cours…".to_string(), ACCENT),
            Status::Done if warns > 0 => (format!("Terminé avec {warns} avertissement(s)"), WARN),
            Status::Done => ("Terminé sans problème".to_string(), OK),
            Status::Failed => ("Échec de la conversion".to_string(), ERR),
        };

        card(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(txt).color(col).strong().size(16.0));
            if let Some(info) = &j.info {
                ui.weak(info);
            }
            ui.add_space(4.0);
            ui.label(format!("Sortie : {}", j.output.display()));
            if let Some(sz) = j.out_size {
                ui.weak(format!("{} · {:.1} s", human(sz), j.secs));
            }
            if j.status == Status::Done {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if ui.button("Ouvrir le PDF").clicked() {
                        open_path(&j.output);
                    }
                    if ui.button("Afficher le dossier").clicked()
                        && let Some(d) = j.output.parent()
                    {
                        open_path(d);
                    }
                });
            }
        });

        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Rapport").strong());
            if warns > 0 {
                ui.label(RichText::new(format!("⚠ {warns}")).color(WARN));
            }
            if errs > 0 {
                ui.label(RichText::new(format!("✖ {errs}")).color(ERR));
            }
            ui.checkbox(&mut self.show_details, "Détails techniques");
        });

        let Some(j) = self.selected.and_then(|i| self.jobs.get(i)) else { return };
        egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
            if j.log.is_empty() && j.status == Status::Done {
                ui.weak("Rien à signaler.");
            }
            // Regroupe les messages identiques (ex.: « Ignoring 'X' object » répété 40 fois).
            let mut shown: Vec<(Level, &str, usize)> = vec![];
            for l in &j.log {
                let detail = l.text.starts_with('\u{0}');
                if detail && !self.show_details {
                    continue;
                }
                let text = l.text.trim_start_matches('\u{0}');
                match shown.iter_mut().find(|(lv, t, _)| *lv == l.level && *t == text) {
                    Some(e) => e.2 += 1,
                    None => shown.push((l.level, text, 1)),
                }
            }
            for (level, text, n) in shown {
                let (icon, col) = match level {
                    Level::Error => ("✖", ERR),
                    Level::Warn => ("⚠", WARN),
                    Level::Info => ("ℹ", Color32::GRAY),
                };
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(icon).color(col));
                    let suffix = if n > 1 { format!("  (×{n})") } else { String::new() };
                    ui.label(RichText::new(format!("{text}{suffix}")).color(if level == Level::Info {
                        Color32::from_gray(170)
                    } else {
                        col
                    }));
                });
            }
        });
    }
}

fn open_path(p: &Path) {
    #[cfg(windows)]
    let mut c = {
        let mut c = Command::new("explorer");
        c.arg(p);
        c
    };
    #[cfg(target_os = "macos")]
    let mut c = {
        let mut c = Command::new("open");
        c.arg(p);
        c
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut c = {
        let mut c = Command::new("xdg-open");
        c.arg(p);
        c
    };
    let _ = c.spawn();
}
