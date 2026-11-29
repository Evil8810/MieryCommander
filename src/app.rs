use crate::config::{Config, STORAGE_KEY, ThemeChoice};
use crate::dialogs::{CopyMode, Dialog, FtpForm};
use crate::remote;
use crate::fsutil;
use crate::ops::{Job, JobKind};
use crate::panel::{self, Location, Panel, PanelAction};
use crate::rename::MultiRename;
use crate::search::{Search, SearchAction};
use crate::viewer::{QuickView, Viewer};
use eframe::egui::{self, Event, Key, Modifiers, RichText};
use std::path::{Path, PathBuf};
use std::time::Instant;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cmd {
    View,
    Edit,
    NewFile,
    Copy,
    CopySameDir,
    Move,
    Rename,
    Mkdir,
    Delete,
    DeletePermanent,
    Pack,
    Unpack,
    Search,
    MultiRename,
    QuickView,
    Filter,
    ToggleHidden,
    Reload,
    NewTab,
    CloseTab,
    NextTab,
    PrevTab,
    Swap,
    SameDir,
    Hotlist,
    AddHotlist,
    History,
    Back,
    Forward,
    Up,
    Root,
    Home,
    Terminal,
    CopyPaths,
    CopyNames,
    SelectAll,
    DeselectAll,
    Invert,
    SelectPattern,
    DeselectPattern,
    CompareDirs,
    Settings,
    Exit,
    Properties,
    NameToCmdline,
    OpenDefault,
    Keys,
    About,
    SortName,
    SortExt,
    SortSize,
    SortDate,
    FtpConnect,
    FtpDisconnect,
    ClipCopy,
    ClipCut,
    ClipPaste,
    /// Open the folder under the cursor in the other panel.
    OpenInOther,
    /// Open the folder under the cursor in a new tab.
    OpenInNewTab,
    CalcSize,
    /// Add the folder under the cursor to the favourites.
    AddEntryToHotlist,
    /// The active panel goes to the other panel's folder.
    TakeOtherDir,
    BranchView,
    CompareFiles,
    SyncDirs,
    UnpackHere,
    UnpackSmart,
    FontBigger,
    FontSmaller,
    FontReset,
    /// "Open with" → choose any application.
    OpenWith,
    /// Ctrl+PgDn: open the file under the cursor as an archive (also documents).
    OpenAsArchive,
    /// Copy all files out of folders and their subfolders, without the folders.
    SmartCopy,
    CheckUpdates,
    /// Window with the operations log.
    ShowLog,
    /// Mark again what the last operation unmarked.
    RestoreMarks,
    /// Sizes of all folders in the active panel.
    CalcAllSizes,
}

/// What to do once a download for F3/F4/Enter on an FTP file has finished.
pub enum AfterJob {
    View(PathBuf),
    Open(PathBuf),
    Edit { local: PathBuf, conn: usize, remote: String },
}

/// A job waiting for the running one to finish.
pub struct QueuedJob {
    pub kind: JobKind,
    sources: Vec<PathBuf>,
    dest: PathBuf,
    policy: Option<crate::ops::OverwriteAnswer>,
    after: Option<AfterJob>,
}

/// A remote file opened in the editor; uploaded again when it changes.
pub struct FtpEdit {
    pub local: PathBuf,
    pub conn: usize,
    pub remote: String,
    pub mtime: Option<std::time::SystemTime>,
}

pub struct MieryApp {
    pub cfg: Config,
    pub left: Panel,
    pub right: Panel,
    pub right_active: bool,
    pub dialog: Option<Dialog>,
    pub dialog_fresh: bool,
    /// Counts opened dialogs: every dialog is measured afresh, so one with
    /// different content never inherits the (too small) size of the last.
    pub dialog_serial: u64,
    pub job: Option<Job>,
    pub viewers: Vec<Viewer>,
    pub compares: Vec<crate::compare::CompareWindow>,
    pub sync: crate::sync::SyncWindow,
    next_viewer: u64,
    pub quick_view: bool,
    qv: QuickView,
    pub search: Search,
    pub rename: MultiRename,
    pub cmdline: String,
    focus_cmdline: bool,
    pub toast: Option<(String, Instant, bool)>,
    pub(crate) keys: Vec<(Key, Modifiers)>,
    pub(crate) texts: Vec<String>,
    applied_theme: Option<ThemeChoice>,
    pub panel_rects: [egui::Rect; 2],
    pub after_job: Option<AfterJob>,
    /// What a job that is being started should do afterwards (handed to the queue with it).
    pending_after: Option<AfterJob>,
    /// Jobs started while another one runs; they follow one after another.
    pub job_queue: std::collections::VecDeque<QueuedJob>,
    /// The progress window is put away; the job goes on in the background.
    pub job_hidden: bool,
    pub log_open: bool,
    thumbs: crate::thumbs::Thumbs,
    pub ftp_edits: Vec<FtpEdit>,
    pub(crate) ftp_ops: Vec<std::sync::mpsc::Receiver<Result<String, String>>>,
    startup_frames: u8,
    /// Zoom factor currently applied (font size × automatic monitor scale).
    applied_zoom: f32,
    /// Automatic scale for the monitor, worked out once per system scale
    /// factor: (system scale, factor).
    auto_factor: Option<(f32, f32)>,
    /// Running update check (`true` = asked for by the user).
    update_check: Option<(bool, std::sync::mpsc::Receiver<Result<Option<crate::update::Release>, String>>)>,
    /// A found update, shown as soon as no other dialog is open.
    pending_update: Option<crate::update::Release>,
    applied_language: Option<crate::i18n::LangChoice>,
    /// SMB share being made available (kio-fuse / gio / Finder).
    pub smb_mounting: Option<std::sync::mpsc::Receiver<Result<PathBuf, String>>>,
    /// The share `smb_mounting` belongs to (remembered once it worked).
    pub(crate) smb_site: Option<remote::Site>,
    /// Files copied/cut with Ctrl+C / Ctrl+X.
    pub clip: Option<crate::clip::FileClip>,
    pub ftp_connecting: Option<std::sync::mpsc::Receiver<Result<std::sync::Arc<dyn remote::Remote>, remote::ConnectError>>>,
}

impl MieryApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        egui_extras::install_image_loaders(&cc.egui_ctx);
        fsutil::set_ui_context(&cc.egui_ctx);
        // Ctrl+Plus/Minus/0 are handled by us (they also change the saved setting).
        cc.egui_ctx.options_mut(|o| o.zoom_with_keyboard = false);
        crate::fonts::install_in_background(&cc.egui_ctx);
        crate::openwith::warm_up();
        let cfg: Config = cc
            .storage
            .and_then(|s| eframe::get_value(s, STORAGE_KEY))
            .unwrap_or_default();
        let home = dirs::home_dir().unwrap_or_else(|| "/".into());
        let cwd = std::env::current_dir().unwrap_or_else(|_| home.clone());
        // A path on the command line opens in the left panel.
        let arg_dir = std::env::args().nth(1).map(PathBuf::from).filter(|p| p.is_dir());
        let left_paths = match &arg_dir {
            Some(p) => vec![p.clone()],
            None if cfg.left_tabs.is_empty() => vec![cwd],
            None => cfg.left_tabs.clone(),
        };
        let right_paths = if cfg.right_tabs.is_empty() {
            vec![home]
        } else {
            cfg.right_tabs.clone()
        };
        // Look for a new version in the background (never in tests).
        let check_updates = cfg.check_updates && !cfg!(test);
        let left = Panel::new(&left_paths, cfg.left_active, cfg.show_hidden, cfg.dirs_first);
        let right = Panel::new(&right_paths, cfg.right_active, cfg.show_hidden, cfg.dirs_first);
        let (mut left, mut right) = (left, right);
        for (panel, sort) in [(&mut left, cfg.left_sort), (&mut right, cfg.right_sort)] {
            if let Some((key, desc)) = sort {
                for t in &mut panel.tabs {
                    (t.sort, t.desc) = (key, desc);
                }
            }
        }
        let mut app = MieryApp {
            cfg,
            left,
            right,
            right_active: false,
            dialog: None,
            dialog_fresh: false,
            dialog_serial: 0,
            job: None,
            viewers: Vec::new(),
            compares: Vec::new(),
            sync: crate::sync::SyncWindow::new(),
            next_viewer: 0,
            quick_view: false,
            qv: QuickView::default(),
            search: Search::new(),
            rename: MultiRename::new(),
            cmdline: String::new(),
            focus_cmdline: false,
            toast: None,
            keys: Vec::new(),
            texts: Vec::new(),
            applied_theme: None,
            panel_rects: [egui::Rect::NOTHING; 2],
            after_job: None,
            pending_after: None,
            job_queue: Default::default(),
            job_hidden: false,
            log_open: false,
            thumbs: Default::default(),
            ftp_edits: Vec::new(),
            ftp_ops: Vec::new(),
            ftp_connecting: None,
            startup_frames: 0,
            applied_zoom: 0.0,
            auto_factor: None,
            update_check: None,
            pending_update: None,
            applied_language: None,
            smb_mounting: None,
            smb_site: None,
            clip: None,
        };
        if check_updates {
            app.start_update_check(false);
        }
        crate::oplog::load_in_background();
        if !cfg!(test) {
            app.auto_connect_sites();
        }
        app
    }

    pub fn active(&mut self) -> &mut Panel {
        if self.right_active { &mut self.right } else { &mut self.left }
    }

    pub fn active_ref(&self) -> &Panel {
        if self.right_active { &self.right } else { &self.left }
    }

    pub fn other(&mut self) -> &mut Panel {
        if self.right_active { &mut self.left } else { &mut self.right }
    }

    pub fn other_ref(&self) -> &Panel {
        if self.right_active { &self.left } else { &self.right }
    }

    pub fn active_dir(&self) -> PathBuf {
        self.active_ref().tab().loc.real_dir()
    }

    pub fn notify(&mut self, msg: impl Into<String>, is_error: bool) {
        self.toast = Some((msg.into(), Instant::now(), is_error));
    }

    pub fn open_dialog(&mut self, d: Dialog) {
        self.dialog = Some(d);
        self.dialog_fresh = true;
        self.dialog_serial += 1;
    }

    pub fn reload_all(&mut self) {
        let (h, d) = (self.cfg.show_hidden, self.cfg.dirs_first);
        for t in self.left.tabs.iter_mut().chain(self.right.tabs.iter_mut()) {
            t.reload(h, d);
        }
    }

    /// Remove the marks from these entries in all tabs.
    fn unmark(&mut self, paths: &[PathBuf]) {
        if paths.is_empty() {
            return;
        }
        let paths: std::collections::HashSet<&PathBuf> = paths.iter().collect();
        for t in self.left.tabs.iter_mut().chain(self.right.tabs.iter_mut()) {
            if t.marked.is_empty() {
                continue;
            }
            let before = t.marked.clone();
            for e in &t.entries {
                if paths.contains(&e.path) {
                    t.marked.remove(&e.name);
                }
            }
            if t.marked.len() != before.len() {
                t.last_marked = before;
            }
        }
    }

    pub fn navigate_active(&mut self, loc: Location) {
        let (h, d) = (self.cfg.show_hidden, self.cfg.dirs_first);
        self.active().tab_mut().navigate(loc, h, d);
    }

    /// Navigate the active panel to the folder of `file` and put the cursor on it.
    pub fn goto_file(&mut self, file: &Path) {
        if let Some(parent) = file.parent() {
            self.navigate_active(Location::Dir(parent.to_path_buf()));
            let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
            self.active().tab_mut().select_name(&name);
        }
    }

    pub fn start_job(&mut self, kind: JobKind, sources: Vec<PathBuf>, dest: PathBuf, ctx: &egui::Context) {
        self.start_job_with_policy(kind, sources, dest, ctx, None);
    }

    /// Start a job – or, while another one runs, put it in the queue; it
    /// starts by itself when the running one is done.
    pub fn start_job_with_policy(
        &mut self,
        kind: JobKind,
        sources: Vec<PathBuf>,
        dest: PathBuf,
        ctx: &egui::Context,
        policy: Option<crate::ops::OverwriteAnswer>,
    ) {
        let after = self.pending_after.take();
        if self.job.is_some() {
            self.notify(
                lf!("{} – kommt nach dem laufenden Vorgang dran ({} in der Warteschlange)", "{} – starts after the running operation ({} queued)", kind.title(), self.job_queue.len() + 1),
                false,
            );
            self.job_queue.push_back(QueuedJob { kind, sources, dest, policy, after });
            return;
        }
        self.after_job = after;
        self.launch(kind, sources, dest, ctx, policy);
    }

    fn launch(&mut self, kind: JobKind, sources: Vec<PathBuf>, dest: PathBuf, ctx: &egui::Context, policy: Option<crate::ops::OverwriteAnswer>) {
        crate::ops::VERIFY.store(self.cfg.verify_copy, std::sync::atomic::Ordering::Relaxed);
        self.job_hidden = false;
        self.job = Some(Job::start_with_policy(kind, sources, dest, ctx.clone(), policy));
    }

    fn open_viewer(&mut self, path: &Path) {
        self.next_viewer += 1;
        self.viewers.push(Viewer::new(self.next_viewer, path));
    }

    fn keyboard_for_panels(&self, ctx: &egui::Context) -> bool {
        let question = self
            .job
            .as_ref()
            .is_some_and(|j| j.progress.lock().unwrap().question.is_some());
        self.dialog.is_none() && !question && !ctx.egui_wants_keyboard_input()
    }

    // ------------------------------------------------------------------------
    // Commands
    // ------------------------------------------------------------------------

    pub fn run(&mut self, cmd: Cmd, ctx: &egui::Context) {
        let (h, d) = (self.cfg.show_hidden, self.cfg.dirs_first);
        let loc = self.active_ref().tab().loc.clone();
        let in_archive = matches!(loc, Location::Archive { .. });
        let local = loc.dir().is_some();
        let remote = loc.ftp().map(|(id, _)| id);
        // F3/F4/Enter on a remote file: download into the cache first.
        if let Some(id) = remote
            && matches!(cmd, Cmd::View | Cmd::Edit | Cmd::OpenDefault)
        {
            if let Some(e) = self.active_ref().tab().current().cloned()
                && !e.is_dir
                && !e.is_parent
            {
                self.download_and(id, &e, cmd, ctx);
            }
            return;
        }
        // …and a file inside an archive: extract it into the cache first.
        if let Location::Archive { file, inner } = &loc
            && matches!(cmd, Cmd::View | Cmd::Edit | Cmd::OpenDefault)
        {
            if let Some(e) = self.active_ref().tab().current().cloned()
                && !e.is_dir
                && !e.is_parent
            {
                let cache = std::env::temp_dir()
                    .join(format!("miery-archive-{}", std::process::id()))
                    .join(file.file_name().unwrap_or_default());
                let local = cache.join(&e.name);
                let _ = std::fs::create_dir_all(&cache);
                let _ = std::fs::remove_file(&local);
                self.pending_after = Some(match cmd {
                    Cmd::View => AfterJob::View(local),
                    _ => {
                        if cmd == Cmd::Edit {
                            self.notify(l!("Bearbeitet wird eine Kopie – Änderungen landen nicht im Archiv", "You are editing a copy – changes are not saved into the archive"), false);
                        }
                        AfterJob::Open(local)
                    }
                });
                let kind = JobKind::Extract { archive: file.clone(), base: inner.clone() };
                self.start_job(kind, vec![e.path.clone()], cache, ctx);
            }
            return;
        }
        match cmd {
            Cmd::View => {
                let cur = self.active_ref().tab().current().cloned();
                match cur {
                    Some(e) if !e.is_dir && !in_archive => self.open_viewer(&e.path),
                    Some(e) if e.is_dir && !e.is_parent => {
                        self.active().tab_mut().calc_dir_size(&e);
                    }
                    _ => {}
                }
            }
            Cmd::Edit => {
                if let Some(e) = self.active_ref().tab().current().cloned()
                    && !e.is_dir
                    && !in_archive
                    && let Err(err) = fsutil::open_with(&self.cfg.editor, &e.path)
                {
                    self.notify(format!("Editor: {err}"), true);
                }
            }
            Cmd::OpenDefault => {
                if let Some(e) = self.active_ref().tab().current().cloned()
                    && !e.is_parent
                    && !in_archive
                    && let Err(err) = fsutil::open_default(&e.path)
                {
                    self.notify(err, true);
                }
            }
            Cmd::ShowLog => self.log_open = !self.log_open,
            Cmd::RestoreMarks => {
                if self.active().tab_mut().restore_marks() == 0 {
                    self.notify(l!("Keine frühere Markierung in diesem Ordner", "No earlier selection in this folder"), false);
                }
            }
            Cmd::CalcAllSizes => {
                if !local {
                    self.notify(l!("Ordnergrößen gibt es nur für lokale Ordner", "Folder sizes are only available for local folders"), true);
                    return;
                }
                self.active().tab_mut().calc_all_sizes();
            }
            Cmd::CheckUpdates => {
                self.notify(l!("Suche nach Updates…", "Checking for updates…"), false);
                self.start_update_check(true);
            }
            Cmd::OpenWith => {
                let files = self.open_with_files();
                if files.is_empty() {
                    self.notify(l!("„Öffnen mit“ geht nur mit lokalen Dateien", "“Open with” only works with local files"), true);
                    return;
                }
                #[cfg(windows)]
                if let Err(e) = crate::openwith::system_dialog(&files[0]) {
                    self.notify(e, true);
                }
                #[cfg(not(windows))]
                {
                    let suggested = crate::openwith::apps_for(&files[0]);
                    self.open_dialog(Dialog::OpenWith { files, filter: String::new(), suggested, all: crate::openwith::all_apps(), command: String::new() });
                }
            }
            Cmd::NewFile => {
                if local {
                    self.open_dialog(Dialog::NewFile { name: String::new() });
                }
            }
            Cmd::Copy | Cmd::Move | Cmd::CopySameDir => self.prepare_copy_move(cmd),
            Cmd::Rename => {
                if let Some(e) = self.active_ref().tab().current().cloned()
                    && !e.is_parent
                    && !in_archive
                {
                    // In the branch view the name is a relative path: rename only the file name.
                    let name = e.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or(e.name.clone());
                    self.open_dialog(Dialog::Rename { from: e.path.clone(), name, ftp: remote });
                }
            }
            Cmd::Mkdir => {
                if !in_archive {
                    self.open_dialog(Dialog::Mkdir { name: String::new() });
                }
            }
            Cmd::Delete | Cmd::DeletePermanent => {
                let sel = self.active_ref().tab().selection();
                let paths: Vec<PathBuf> = sel.iter().map(|e| e.path.clone()).collect();
                if paths.is_empty() {
                    return;
                }
                if let Location::Archive { file, .. } = &loc {
                    // ZIP and TAR can be changed; always asked, there is no trash in an archive.
                    if crate::archive::can_modify(file) {
                        self.open_dialog(Dialog::Delete { paths, permanent: true, ftp: None, archive: Some(file.clone()), no_trash: false });
                    } else {
                        self.notify(crate::archive::cannot_modify_reason(file), true);
                    }
                    return;
                }
                if let Some(id) = remote {
                    let dirs = sel.iter().filter(|e| e.is_dir).map(|e| e.path.clone()).collect();
                    self.open_dialog(Dialog::Delete { paths, permanent: true, ftp: Some((id, dirs)), archive: None, no_trash: false });
                    return;
                }
                let permanent = cmd == Cmd::DeletePermanent || !self.cfg.delete_to_trash;
                if self.cfg.confirm_delete || permanent {
                    self.open_dialog(Dialog::Delete { paths, permanent, ftp: None, archive: None, no_trash: false });
                } else {
                    self.start_job(JobKind::Delete { to_trash: true }, paths, PathBuf::new(), ctx);
                }
            }
            Cmd::Pack => {
                if !local {
                    self.notify(l!("Packen geht nur in lokalen Ordnern", "Packing only works in local folders"), true);
                    return;
                }
                let sel = self.active_ref().tab().selection();
                if sel.is_empty() {
                    return;
                }
                let base = if sel.len() == 1 {
                    sel[0].split_name().0.to_string()
                } else {
                    self.active_ref().tab().title()
                };
                let target = self.other_ref().tab().loc.real_dir().join(format!("{base}.zip"));
                self.open_dialog(Dialog::Pack {
                    sources: sel.into_iter().map(|e| e.path).collect(),
                    target: target.to_string_lossy().into_owned(),
                });
            }
            Cmd::Unpack | Cmd::UnpackHere | Cmd::UnpackSmart => {
                // All selected archives (or the one under the cursor).
                let archives: Vec<PathBuf> = self
                    .active_ref()
                    .tab()
                    .selection()
                    .into_iter()
                    .filter(|e| !e.is_dir && crate::archive::is_archive(&e.path))
                    .map(|e| e.path)
                    .collect();
                if !local || archives.is_empty() {
                    self.notify(l!("Bitte ein Archiv auswählen (zip, 7z, rar, tar.gz …)", "Please select an archive (zip, 7z, rar, tar.gz …)"), true);
                    return;
                }
                let here = self.active_dir();
                match cmd {
                    Cmd::Unpack => {
                        let dest = match self.other_ref().tab().loc.dir() {
                            Some(d) => d.to_path_buf(),
                            None => here,
                        };
                        self.open_dialog(Dialog::Unpack { archives, target: dest.to_string_lossy().into_owned(), smart: true });
                    }
                    _ => self.start_job(JobKind::Unpack { smart: cmd == Cmd::UnpackSmart }, archives, here, ctx),
                }
            }
            Cmd::Search => {
                let dir = self.active_dir();
                self.search.open_at(&dir);
            }
            Cmd::MultiRename => {
                if !local {
                    self.notify(l!("Mehrfach-Umbenennen geht nur in lokalen Ordnern", "Multi-rename only works in local folders"), true);
                    return;
                }
                let files: Vec<(PathBuf, bool)> =
                    self.active_ref().tab().selection().into_iter().map(|e| (e.path, e.is_dir)).collect();
                if !files.is_empty() {
                    self.rename.start(files);
                }
            }
            Cmd::QuickView => self.quick_view = !self.quick_view,
            Cmd::Filter => {
                let side = if self.right_active { "right" } else { "left" };
                let t = self.active().tab_mut();
                t.filter_open = true;
                ctx.memory_mut(|m| m.request_focus(egui::Id::new(format!("{side}_filter"))));
            }
            Cmd::ToggleHidden => {
                self.cfg.show_hidden = !self.cfg.show_hidden;
                self.reload_all();
            }
            Cmd::Reload => self.reload_all(),
            Cmd::NewTab => {
                let loc = self.active_ref().tab().loc.real_dir();
                let p = self.active();
                p.tabs.insert(p.active + 1, panel::Tab::new(loc, h, d));
                p.active += 1;
            }
            Cmd::CloseTab => {
                let p = self.active();
                if p.tabs.len() > 1 {
                    p.tabs.remove(p.active);
                    p.active = p.active.min(p.tabs.len() - 1);
                }
            }
            Cmd::NextTab => {
                let p = self.active();
                p.active = (p.active + 1) % p.tabs.len();
            }
            Cmd::PrevTab => {
                let p = self.active();
                p.active = (p.active + p.tabs.len() - 1) % p.tabs.len();
            }
            Cmd::Swap => std::mem::swap(&mut self.left, &mut self.right),
            Cmd::SyncDirs => match (self.left.tab().loc.dir(), self.right.tab().loc.dir()) {
                (Some(l), Some(r)) => {
                    let (l, r) = (l.to_path_buf(), r.to_path_buf());
                    self.sync.open_with(&l, &r);
                }
                _ => self.notify(l!("Synchronisieren geht nur zwischen zwei lokalen Ordnern (auch eingebundene Netzlaufwerke)", "Synchronizing only works between two local folders (mounted network drives included)"), true),
            },
            Cmd::CompareFiles => match self.compare_pair() {
                Ok((a, b)) => {
                    self.next_viewer += 1;
                    self.compares.push(crate::compare::CompareWindow::new(self.next_viewer, a, b));
                }
                Err(msg) => self.notify(msg, true),
            },
            Cmd::BranchView => {
                if !local {
                    self.notify(l!("Branch-View gibt es nur für lokale Ordner", "Branch view is only available for local folders"), true);
                    return;
                }
                let t = self.active().tab_mut();
                t.branch = !t.branch;
                t.marked.clear();
                t.reload(h, d);
            }
            Cmd::TakeOtherDir => {
                let other = self.other_ref().tab().loc.clone();
                self.active().tab_mut().navigate(other, h, d);
            }
            Cmd::SameDir => {
                let loc = self.active_ref().tab().loc.clone();
                self.other().tab_mut().navigate(loc, h, d);
            }
            Cmd::Hotlist => self.open_dialog(Dialog::Hotlist),
            Cmd::AddHotlist => {
                let dir = self.active_dir();
                if !self.cfg.hotlist.contains(&dir) {
                    self.cfg.hotlist.push(dir.clone());
                }
                self.notify(lf!("Zu Favoriten hinzugefügt: {}", "Added to favourites: {}", dir.to_string_lossy()), false);
            }
            Cmd::History => self.open_dialog(Dialog::History),
            Cmd::Back => self.active().tab_mut().go_back(h, d),
            Cmd::Forward => self.active().tab_mut().go_forward(h, d),
            Cmd::Up => self.active().tab_mut().go_up(h, d),
            Cmd::Root => {
                let root = fsutil::root_of(&self.active_dir());
                self.navigate_active(Location::Dir(root));
            }
            Cmd::Home => {
                if let Some(home) = dirs::home_dir() {
                    self.navigate_active(Location::Dir(home));
                }
            }
            Cmd::Terminal => {
                let dir = self.active_dir();
                if let Err(e) = fsutil::open_terminal(&self.cfg.terminal, &dir) {
                    self.notify(e, true);
                }
            }
            Cmd::CopyPaths | Cmd::CopyNames => {
                let sel = self.active_ref().tab().selection();
                let text: Vec<String> = sel
                    .iter()
                    .map(|e| {
                        if cmd == Cmd::CopyPaths {
                            e.path.to_string_lossy().into_owned()
                        } else {
                            e.name.clone()
                        }
                    })
                    .collect();
                ctx.copy_text(text.join("\n"));
                self.notify(lf!("{} Eintrag/Einträge in die Zwischenablage kopiert", "{} item(s) copied to the clipboard", sel.len()), false);
            }
            Cmd::SelectAll => self.active().tab_mut().mark_all(true),
            Cmd::DeselectAll => self.active().tab_mut().mark_all(false),
            Cmd::Invert => self.active().tab_mut().invert_marks(),
            Cmd::SelectPattern => self.open_dialog(Dialog::Pattern { select: true, mask: "*.*".into() }),
            Cmd::DeselectPattern => self.open_dialog(Dialog::Pattern { select: false, mask: "*.*".into() }),
            Cmd::CompareDirs => self.compare_dirs(),
            Cmd::Settings => self.open_dialog(Dialog::Settings),
            Cmd::SmartCopy => {
                let sources: Vec<PathBuf> = self.active_ref().tab().selection().into_iter().filter(|e| !e.is_parent).map(|e| e.path).collect();
                if !local || sources.is_empty() {
                    self.notify(l!("Smart kopieren geht mit Ordnern in lokalen Ordnern (auch Netzlaufwerken)", "Smart copy works with folders in local folders (network drives too)"), true);
                    return;
                }
                let target = match self.other_ref().tab().loc.dir() {
                    Some(d) => d.to_path_buf(),
                    None => self.active_dir(),
                };
                self.open_dialog(Dialog::SmartCopy { sources, target: target.to_string_lossy().into_owned(), mask: String::new(), is_move: false });
            }
            Cmd::OpenAsArchive => {
                if let Some(e) = self.active_ref().tab().current().cloned()
                    && !e.is_dir
                    && local
                    && crate::archive::can_browse(&e.path)
                {
                    self.navigate_active(Location::Archive { file: e.path, inner: String::new() });
                }
            }
            Cmd::FontBigger | Cmd::FontSmaller | Cmd::FontReset => {
                self.cfg.font_scale = match cmd {
                    Cmd::FontBigger => step_font(self.cfg.font_scale, 1),
                    Cmd::FontSmaller => step_font(self.cfg.font_scale, -1),
                    _ => 1.0,
                };
                self.notify(lf!("Schriftgröße {:.0} %", "Font size {:.0} %", self.cfg.font_scale * 100.0), false);
            }
            Cmd::Exit => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            Cmd::Properties => {
                if let Some(e) = self.active_ref().tab().current().cloned()
                    && !e.is_parent
                {
                    self.open_dialog(Dialog::properties(&e, local));
                }
            }
            Cmd::NameToCmdline => {
                if let Some(e) = self.active_ref().tab().current() {
                    let name = if e.name.contains(' ') { format!("\"{}\"", e.name) } else { e.name.clone() };
                    if !self.cmdline.is_empty() && !self.cmdline.ends_with(' ') {
                        self.cmdline.push(' ');
                    }
                    self.cmdline.push_str(&name);
                    self.cmdline.push(' ');
                    self.focus_cmdline = true;
                }
            }
            Cmd::Keys => self.open_dialog(Dialog::Keys),
            Cmd::About => self.open_dialog(Dialog::Message {
                title: l!("Über MieryCommander", "About MieryCommander").into(),
                text: lf!("MieryCommander {}\nEin schneller, zweispaltiger Dateimanager.\nGeschrieben in Rust mit egui – für Linux und macOS.", "MieryCommander {}\nA fast, dual-pane file manager.\nWritten in Rust with egui – for Linux and macOS.",
                    env!("CARGO_PKG_VERSION")
                ),
            }),
            Cmd::SortName | Cmd::SortExt | Cmd::SortSize | Cmd::SortDate => {
                let key = match cmd {
                    Cmd::SortName => panel::SortKey::Name,
                    Cmd::SortExt => panel::SortKey::Ext,
                    Cmd::SortSize => panel::SortKey::Size,
                    _ => panel::SortKey::Date,
                };
                let t = self.active().tab_mut();
                if t.sort == key {
                    t.desc = !t.desc;
                } else {
                    t.sort = key;
                    t.desc = false;
                }
                t.apply_view(d);
            }
            Cmd::FtpConnect => {
                let form = FtpForm::new(&self.cfg.sites);
                self.open_dialog(Dialog::FtpConnect(form));
            }
            Cmd::ClipCopy | Cmd::ClipCut => self.clip_put(cmd == Cmd::ClipCut),
            Cmd::ClipPaste => self.clip_paste(ctx),
            Cmd::OpenInOther | Cmd::OpenInNewTab | Cmd::AddEntryToHotlist | Cmd::CalcSize => {
                let Some(e) = self.active_ref().tab().current().cloned() else { return };
                if !e.is_dir {
                    return;
                }
                if cmd == Cmd::CalcSize {
                    self.active().tab_mut().calc_dir_size(&e);
                    return;
                }
                // The folder as a location (".." = parent of the current one).
                let target = if e.is_parent {
                    self.active_ref().tab().loc.parent_loc()
                } else {
                    match &loc {
                        Location::Dir(_) => Some(Location::Dir(e.path.clone())),
                        Location::Ftp { id, .. } => Some(Location::Ftp { id: *id, path: e.path.to_string_lossy().into_owned() }),
                        Location::Archive { file, .. } => Some(Location::Archive {
                            file: file.clone(),
                            inner: format!("{}/", e.path.to_string_lossy()),
                        }),
                    }
                };
                let Some(target) = target else { return };
                match cmd {
                    Cmd::OpenInOther => self.other().tab_mut().navigate(target, h, d),
                    Cmd::OpenInNewTab => {
                        let p = self.active();
                        p.tabs.insert(p.active + 1, panel::Tab::new_at(target, h, d));
                        p.active += 1;
                    }
                    _ => match target.dir() {
                        Some(dir) => {
                            if !self.cfg.hotlist.iter().any(|x| x == dir) {
                                self.cfg.hotlist.push(dir.to_path_buf());
                            }
                            self.notify(lf!("Zu Favoriten hinzugefügt: {}", "Added to favourites: {}", dir.display()), false);
                        }
                        None => self.notify(l!("Nur lokale Ordner können Favoriten sein", "Only local folders can be favourites"), true),
                    },
                }
            }
            Cmd::FtpDisconnect => match remote {
                Some(id) => self.ftp_disconnect(id),
                None => self.notify(l!("Das aktive Panel ist mit keinem Server verbunden", "The active panel is not connected to a server"), true),
            },
        }
    }

    /// Rename a file or folder (local, or on the server `ftp`) to `name`.
    pub fn rename_entry(&mut self, from: &Path, name: &str, ftp: Option<usize>) {
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        if name.contains('/') || (cfg!(windows) && name.contains('\\')) || name == "." || name == ".." {
            self.notify(l!("Der Name darf keinen Schrägstrich enthalten (zum Verschieben F6 nutzen)", "The name must not contain a slash (use F6 to move)"), true);
            return;
        }
        if let Some(id) = ftp {
            let from = from.to_string_lossy().into_owned();
            let to = remote::join(&remote::parent(&from).unwrap_or_else(|| "/".into()), name);
            if to != from {
                self.spawn_ftp_op(move || {
                    let c = remote::get(id).ok_or(l!("Verbindung zum Server ist getrennt", "The connection to the server is closed"))?;
                    if c.list(&remote::parent(&to).unwrap_or_else(|| "/".into())).is_ok_and(|v| v.iter().any(|e| e.name == remote::file_name(&to))) {
                        return Err(lf!("{to} existiert bereits", "{to} already exists"));
                    }
                    c.rename(&from, &to).map(|_| l!("Umbenannt", "Renamed").to_string())
                });
            }
            return;
        }
        let target = from.with_file_name(name);
        if target == from {
            return;
        }
        // Only a change of upper/lower case on a file system that ignores case
        // (Windows, macOS): then "target" is the very same file, not another one.
        let same_file = match (std::fs::canonicalize(&target), std::fs::canonicalize(from)) {
            (Ok(a), Ok(b)) => a == b,
            _ => false,
        };
        if target.exists() && !same_file {
            self.notify(lf!("{} existiert bereits", "{} already exists", target.to_string_lossy()), true);
        } else if let Err(e) = std::fs::rename(from, &target) {
            self.notify(lf!("Umbenennen: {e}", "Rename: {e}"), true);
        } else {
            self.reload_all();
            self.active().tab_mut().select_name(name);
        }
    }

    /// Files for "Open with": the selection in a local folder (not "..").
    pub fn open_with_files(&self) -> Vec<PathBuf> {
        let tab = self.active_ref().tab();
        if tab.loc.dir().is_none() {
            return Vec::new();
        }
        tab.selection().into_iter().filter(|e| !e.is_parent).map(|e| e.path).collect()
    }

    /// Which two files to compare: two marked files in the active panel, or
    /// the file under the cursor in each panel.
    fn compare_pair(&self) -> Result<(PathBuf, PathBuf), String> {
        let hint = l!("Bitte zwei Dateien markieren oder in beiden Panels je eine Datei auswählen", "Please mark two files or select one file in each panel");
        let act = self.active_ref().tab();
        if act.loc.dir().is_none() {
            return Err(l!("Vergleichen geht nur mit lokalen Dateien", "Comparing only works with local files").into());
        }
        let marked: Vec<PathBuf> =
            act.entries.iter().filter(|e| act.marked.contains(&e.name) && !e.is_dir).map(|e| e.path.clone()).collect();
        if marked.len() == 2 {
            return Ok((marked[0].clone(), marked[1].clone()));
        }
        let oth = self.other_ref().tab();
        match (act.current(), oth.current(), oth.loc.dir()) {
            (Some(a), Some(b), Some(_)) if !a.is_dir && !b.is_dir => {
                // Keep "left file left": the order follows the panels on screen.
                if self.right_active { Ok((b.path.clone(), a.path.clone())) } else { Ok((a.path.clone(), b.path.clone())) }
            }
            _ => Err(hint.into()),
        }
    }

    /// Ctrl+C / Ctrl+X: remember the selection (and offer local files to the system).
    fn clip_put(&mut self, cut: bool) {
        let tab = self.active_ref().tab();
        let sel = tab.selection();
        if sel.is_empty() {
            return;
        }
        let source = match &tab.loc {
            Location::Dir(_) => crate::clip::ClipSource::Local,
            Location::Ftp { id, .. } => crate::clip::ClipSource::Remote(*id),
            Location::Archive { file, inner } => {
                if cut {
                    self.notify(l!("Aus Archiven kann nur kopiert werden", "Archives can only be copied from"), true);
                    return;
                }
                crate::clip::ClipSource::Archive { file: file.clone(), inner: inner.clone() }
            }
        };
        let paths: Vec<PathBuf> = sel.iter().map(|e| e.path.clone()).collect();
        let dirs = sel.iter().filter(|e| e.is_dir).map(|e| e.path.clone()).collect();
        if source == crate::clip::ClipSource::Local {
            crate::clip::to_system(&paths);
        }
        let n = paths.len();
        self.clip = Some(crate::clip::FileClip { paths, dirs, cut, source });
        self.active().tab_mut().marked.clear();
        self.notify(
            lf!("{n} Element(e) {} – mit Strg+V einfügen", "{n} item(s) {} – paste with Ctrl+V", if cut { l!("ausgeschnitten", "cut") } else { l!("kopiert", "copied") }),
            false,
        );
    }

    /// Paths that are cut and shown dimmed in the panels.
    pub fn cut_paths(&self) -> Vec<PathBuf> {
        match &self.clip {
            Some(c) if c.cut => c.paths.clone(),
            _ => Vec::new(),
        }
    }

    /// Ctrl+V: paste into the active panel's folder.
    fn clip_paste(&mut self, ctx: &egui::Context) {
        use crate::clip::{ClipSource, FileClip};
        // Files copied in another program win, unless they are ours anyway.
        let clip = match (crate::clip::from_system(), self.clip.clone()) {
            (Some((paths, cut)), mine) if mine.as_ref().is_none_or(|m| m.paths != paths) => {
                let dirs = paths.iter().filter(|p| p.is_dir()).cloned().collect();
                Some(FileClip { paths, dirs, cut, source: ClipSource::Local })
            }
            (_, mine) => mine,
        };
        let Some(clip) = clip else {
            self.notify(l!("Die Zwischenablage enthält keine Dateien", "The clipboard contains no files"), true);
            return;
        };
        let target = self.active_ref().tab().loc.clone();
        let (kind, dest, policy) = match (&clip.source, &target) {
            (ClipSource::Local, Location::Dir(dir)) => {
                let same_dir = clip.paths.iter().all(|p| p.parent() == Some(dir.as_path()));
                if clip.cut && same_dir {
                    self.notify(l!("Die Dateien liegen bereits in diesem Ordner", "The files are already in this folder"), false);
                    return;
                }
                let kind = if clip.cut { JobKind::Move } else { JobKind::Copy };
                // A copy into the same folder becomes "name (2).ext".
                let policy = same_dir.then_some(crate::ops::OverwriteAnswer::Rename);
                (kind, dir.clone(), policy)
            }
            (ClipSource::Local, Location::Ftp { id, path }) => {
                (JobKind::Upload { conn: *id, delete_source: clip.cut, overwrite: false }, PathBuf::from(path), None)
            }
            (ClipSource::Remote(id), Location::Dir(dir)) => (
                JobKind::Download { conn: *id, dirs: clip.dirs.clone(), delete_source: clip.cut },
                dir.clone(),
                None,
            ),
            (ClipSource::Archive { file, inner }, Location::Dir(dir)) => {
                (JobKind::Extract { archive: file.clone(), base: inner.clone() }, dir.clone(), None)
            }
            (ClipSource::Local, Location::Archive { file, inner }) => {
                if !crate::archive::can_modify(file) {
                    self.notify(crate::archive::cannot_modify_reason(file), true);
                    return;
                }
                (JobKind::ArchiveAdd { archive: file.clone(), inner: inner.clone(), delete_source: clip.cut }, PathBuf::new(), None)
            }
            (ClipSource::Remote(from), Location::Ftp { id, path }) => (
                JobKind::RemoteCopy { from: *from, to: *id, dirs: clip.dirs.clone(), delete_source: clip.cut },
                PathBuf::from(path),
                None,
            ),
            _ => {
                self.notify(l!("Das geht nur über einen lokalen Ordner (Archiv ↔ Server, Archiv ↔ Archiv)", "This only works through a local folder (archive ↔ server, archive ↔ archive)"), true);
                return;
            }
        };
        self.start_job_with_policy(kind, clip.paths.clone(), dest, ctx, policy);
        if clip.cut {
            self.clip = None; // moved files are gone from their old place
        }
    }

    pub fn ftp_disconnect(&mut self, id: usize) {
        remote::disconnect(id);
        let (h, d) = (self.cfg.show_hidden, self.cfg.dirs_first);
        let home = dirs::home_dir().unwrap_or_else(|| "/".into());
        for t in self.left.tabs.iter_mut().chain(self.right.tabs.iter_mut()) {
            if t.loc.ftp().is_some_and(|(i, _)| i == id) {
                t.navigate(Location::Dir(home.clone()), h, d);
            }
        }
        self.notify(l!("Verbindung getrennt", "Disconnected"), false);
    }

    /// Run a small FTP operation (mkdir, rename, …) off the UI thread.
    pub fn spawn_ftp_op(&mut self, f: impl FnOnce() -> Result<String, String> + Send + 'static) {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(f());
        });
        self.ftp_ops.push(rx);
    }

    fn poll_ftp(&mut self, ctx: &egui::Context) {
        let mut done = Vec::new();
        self.ftp_ops.retain(|rx| match rx.try_recv() {
            Ok(r) => {
                done.push(r);
                false
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => true,
            Err(_) => false,
        });
        for r in done {
            match r {
                Ok(msg) if msg.is_empty() => {}
                Ok(msg) => self.notify(msg, false),
                Err(e) => self.notify(e, true),
            }
            self.reload_all();
        }
        if !self.ftp_ops.is_empty() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }

        if let Some(rx) = &self.ftp_connecting {
            match rx.try_recv() {
                Ok(Ok(conn)) => {
                    self.ftp_connecting = None;
                    self.dialog = None;
                    self.navigate_active(Location::Ftp { id: conn.id(), path: conn.home().to_string() });
                    self.notify(lf!("Verbunden mit {}", "Connected to {}", conn.url()), false);
                }
                Ok(Err(e)) => {
                    self.ftp_connecting = None;
                    if let Some(Dialog::FtpConnect(form)) = &mut self.dialog {
                        match e {
                            remote::ConnectError::UnknownHostKey(fp) => {
                                form.status = None;
                                form.host_key = Some(fp);
                            }
                            remote::ConnectError::Failed(msg) => form.status = Some((true, msg)),
                        }
                    } else {
                        self.notify(e.to_string(), true);
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(std::time::Duration::from_millis(100));
                }
                Err(_) => self.ftp_connecting = None,
            }
        }

        if let Some(rx) = &self.smb_mounting {
            match rx.try_recv() {
                Ok(Ok(path)) => {
                    self.smb_mounting = None;
                    self.dialog = None;
                    self.notify(lf!("SMB-Freigabe eingebunden: {}", "SMB share mounted: {}", path.display()), false);
                    // A network drive that worked is remembered and connected
                    // again at the next start (can be switched off per connection).
                    if let Some(mut site) = self.smb_site.take() {
                        let known = self.cfg.sites.iter().any(|s| {
                            s.protocol == site.protocol && s.host.trim() == site.host.trim() && s.remote_dir.trim_matches('/') == site.remote_dir.trim_matches('/') && s.user == site.user
                        });
                        if !known {
                            if site.name.trim().is_empty() {
                                let share = site.remote_dir.trim_matches('/');
                                site.name = if share.is_empty() { site.host.trim().to_string() } else { format!("{}/{share}", site.host.trim()) };
                            }
                            self.cfg.sites.push(site);
                        }
                    }
                    self.navigate_active(Location::Dir(path));
                }
                Ok(Err(e)) => {
                    self.smb_mounting = None;
                    if let Some(Dialog::FtpConnect(form)) = &mut self.dialog {
                        form.status = Some((true, e));
                    } else {
                        self.notify(e, true);
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(std::time::Duration::from_millis(100));
                }
                Err(_) => self.smb_mounting = None,
            }
        }

        // Files edited from FTP: offer to upload them again after saving.
        if self.dialog.is_none() {
            for i in 0..self.ftp_edits.len() {
                let m = std::fs::metadata(&self.ftp_edits[i].local).and_then(|m| m.modified()).ok();
                if m.is_some() && m != self.ftp_edits[i].mtime {
                    self.ftp_edits[i].mtime = m;
                    let e = &self.ftp_edits[i];
                    let d = Dialog::FtpReupload { local: e.local.clone(), conn: e.conn, remote: e.remote.clone() };
                    self.open_dialog(d);
                    break;
                }
            }
        }
    }

    pub fn start_ftp_connect(&mut self, site: remote::Site, password: String, trusted_host_key: Option<String>) {
        if site.protocol == remote::Protocol::Smb {
            self.smb_site = Some(site.clone());
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let _ = tx.send(crate::smb::mount(&site.host, &site.remote_dir, &site.user, &password));
                fsutil::wake_ui();
            });
            self.smb_mounting = Some(rx);
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(remote::connect(site, password, trusted_host_key));
        });
        self.ftp_connecting = Some(rx);
    }

    /// Download a remote file into the local cache, then view/open/edit it.
    fn download_and(&mut self, id: usize, e: &crate::fsutil::Entry, cmd: Cmd, ctx: &egui::Context) {
        let remote = e.path.to_string_lossy().into_owned();
        let local = remote::cache_dir(id).join(remote.trim_start_matches('/'));
        let dir = local.parent().unwrap_or(Path::new("/")).to_path_buf();
        if let Err(err) = std::fs::create_dir_all(&dir) {
            self.notify(format!("Cache: {err}"), true);
            return;
        }
        let _ = std::fs::remove_file(&local);
        self.pending_after = Some(match cmd {
            Cmd::View => AfterJob::View(local.clone()),
            Cmd::Edit => AfterJob::Edit { local: local.clone(), conn: id, remote },
            _ => AfterJob::Open(local.clone()),
        });
        let kind = JobKind::Download { conn: id, dirs: Vec::new(), delete_source: false };
        self.start_job(kind, vec![e.path.clone()], dir, ctx);
    }

    fn prepare_copy_move(&mut self, cmd: Cmd) {
        let other_loc = self.other_ref().tab().loc.clone();
        self.prepare_copy_move_to(cmd, other_loc);
    }

    /// F5/F6 dialog for the active panel's selection into `other_loc`.
    fn prepare_copy_move_to(&mut self, cmd: Cmd, other_loc: Location) {
        let tab = self.active_ref().tab();
        let sel = tab.selection();
        if sel.is_empty() {
            return;
        }
        let is_move = cmd == Cmd::Move;
        let sources: Vec<PathBuf> = sel.iter().map(|e| e.path.clone()).collect();
        let dirs: Vec<PathBuf> = sel.iter().filter(|e| e.is_dir).map(|e| e.path.clone()).collect();
        let with_slash = |mut t: String| {
            if !t.ends_with('/') {
                t.push('/');
            }
            t
        };
        let dialog = match (&tab.loc, &other_loc) {
            (Location::Archive { .. }, _) if is_move => {
                self.notify(l!("Verschieben aus Archiven wird nicht unterstützt – nutze F5", "Moving out of archives is not supported – use F5"), true);
                return;
            }
            (Location::Archive { file, inner }, Location::Dir(dest)) => Dialog::CopyMove {
                is_move: false,
                sources,
                target: dest.to_string_lossy().into_owned(),
                mode: CopyMode::Extract { archive: file.clone(), inner: inner.clone() },
            },
            (Location::Dir(dir), _) if cmd == Cmd::CopySameDir => {
                if sel.len() != 1 {
                    self.notify(l!("Kopieren im selben Ordner geht nur mit einer Datei", "Copying within the same folder only works with one file"), true);
                    return;
                }
                let target = fsutil::unique_name(dir, &sel[0].name).to_string_lossy().into_owned();
                Dialog::CopyMove { is_move: false, sources, target, mode: CopyMode::Local }
            }
            (Location::Dir(_), Location::Dir(dest)) => Dialog::CopyMove {
                is_move,
                sources,
                target: with_slash(dest.to_string_lossy().into_owned()),
                mode: CopyMode::Local,
            },
            (Location::Dir(_), Location::Ftp { id, path }) => Dialog::CopyMove {
                is_move,
                sources,
                target: with_slash(path.clone()),
                mode: CopyMode::Upload { conn: *id },
            },
            (Location::Ftp { id, .. }, Location::Dir(dest)) if cmd != Cmd::CopySameDir => Dialog::CopyMove {
                is_move,
                sources,
                target: with_slash(dest.to_string_lossy().into_owned()),
                mode: CopyMode::Download { conn: *id, dirs },
            },
            (Location::Dir(_), Location::Archive { file, inner }) => {
                if !crate::archive::can_modify(file) {
                    self.notify(crate::archive::cannot_modify_reason(file), true);
                    return;
                }
                Dialog::CopyMove {
                    is_move,
                    sources,
                    target: format!("{}/{inner}", file.to_string_lossy()),
                    mode: CopyMode::ArchiveAdd { archive: file.clone() },
                }
            }
            (Location::Ftp { id: from, .. }, Location::Ftp { id: to, path }) if cmd != Cmd::CopySameDir => Dialog::CopyMove {
                is_move,
                sources,
                target: with_slash(path.clone()),
                mode: CopyMode::RemoteCopy { from: *from, to: *to, dirs },
            },
            _ => {
                self.notify(l!("Diese Kombination wird nicht unterstützt (Archiv → Server bitte über einen lokalen Ordner)", "This combination is not supported (archive → server: please go through a local folder)"), true);
                return;
            }
        };
        self.open_dialog(dialog);
    }

    /// Mark files that are missing or newer compared to the other panel.
    fn compare_dirs(&mut self) {
        use std::collections::HashMap;
        let (Some(_), Some(_)) = (self.left.tab().loc.dir(), self.right.tab().loc.dir()) else {
            self.notify(l!("Vergleich nur zwischen echten Ordnern möglich", "Comparing only works between real folders"), true);
            return;
        };
        let index = |p: &Panel| -> HashMap<String, (u64, Option<std::time::SystemTime>)> {
            p.tab()
                .entries
                .iter()
                .filter(|e| !e.is_dir)
                .map(|e| (e.name.clone(), (e.size, e.modified)))
                .collect()
        };
        let li = index(&self.left);
        let ri = index(&self.right);
        let mut counts = [0usize; 2];
        for (n, (panel, other)) in [(&mut self.left, &ri), (&mut self.right, &li)].into_iter().enumerate() {
            let t = panel.tab_mut();
            t.marked.clear();
            for e in t.entries.iter().filter(|e| !e.is_dir) {
                let differs = match other.get(&e.name) {
                    None => true,
                    Some((size, mtime)) => {
                        let newer = match (e.modified, mtime) {
                            (Some(a), Some(b)) => a.duration_since(*b).map(|d| d.as_secs() > 2).unwrap_or(false),
                            _ => false,
                        };
                        newer || (*size != e.size && e.modified >= *mtime)
                    }
                };
                if differs {
                    t.marked.insert(e.name.clone());
                    counts[n] += 1;
                }
            }
        }
        self.notify(
            lf!("Vergleich: links {} / rechts {} Datei(en) fehlen oder sind neuer – markiert", "Compare: left {} / right {} file(s) missing or newer – marked", counts[0], counts[1]),
            false,
        );
    }

    // ------------------------------------------------------------------------
    // Keyboard
    // ------------------------------------------------------------------------

    fn handle_keys(&mut self, ctx: &egui::Context) {
        let keys = std::mem::take(&mut self.keys);
        let texts = std::mem::take(&mut self.texts);
        let (h, d) = (self.cfg.show_hidden, self.cfg.dirs_first);

        // An open compare window: N/P jump between differences, Esc closes.
        if self.viewers.is_empty() && !self.compares.is_empty() {
            for (key, m) in keys {
                if !m.is_none() {
                    continue;
                }
                let w = self.compares.last_mut().unwrap();
                match key {
                    Key::Escape => {
                        self.compares.pop();
                        break;
                    }
                    Key::N | Key::ArrowDown => w.jump(1),
                    Key::P | Key::ArrowUp => w.jump(-1),
                    _ => {}
                }
            }
            return;
        }
        // An open lister window takes the keyboard.
        if !self.viewers.is_empty() {
            for (key, m) in keys {
                if m.is_none() && matches!(key, Key::Escape | Key::F3 | Key::Q) {
                    self.viewers.pop();
                    break;
                }
                if let Some(v) = self.viewers.last_mut()
                    && let Some(c) = &mut v.content
                    && c.mode != crate::viewer::Mode::Image
                {
                    match key {
                        Key::Num1 => c.mode = crate::viewer::Mode::Text,
                        Key::Num3 => c.mode = crate::viewer::Mode::Hex,
                        Key::W => v.wrap = !v.wrap,
                        _ => {}
                    }
                }
            }
            return;
        }

        for (key, m) in keys {
            let c = m.command;
            let s = m.shift;
            let a = m.alt;
            let page = 20isize;
            let cmd = match (key, c, s, a) {
                (Key::Tab, false, false, false) => {
                    self.right_active = !self.right_active;
                    None
                }
                (Key::Tab, true, false, false) => Some(Cmd::NextTab),
                (Key::Tab, true, true, false) => Some(Cmd::PrevTab),
                (Key::ArrowUp | Key::ArrowDown | Key::PageUp | Key::PageDown | Key::Home | Key::End, false, shift, false) => {
                    let t = self.active().tab_mut();
                    t.quick_search.clear();
                    let start = t.cursor;
                    match key {
                        Key::ArrowUp => t.move_cursor(-1),
                        Key::ArrowDown => t.move_cursor(1),
                        Key::PageUp => t.move_cursor(-page),
                        Key::PageDown => t.move_cursor(page),
                        Key::Home => t.move_cursor(-(t.entries.len() as isize)),
                        _ => t.move_cursor(t.entries.len() as isize),
                    }
                    if shift {
                        // Shift+arrows mark the range we moved over (like TC).
                        let (lo, hi) = if t.cursor > start { (start, t.cursor - 1) } else { (t.cursor + 1, start) };
                        if t.cursor != start {
                            for i in lo..=hi {
                                t.toggle_mark(i);
                            }
                        }
                    }
                    None
                }
                (Key::Enter, false, false, false) => {
                    let cur = self.active_ref().tab().cursor;
                    self.open_entry(cur, ctx);
                    None
                }
                (Key::Enter, false, false, true) => Some(Cmd::Properties),
                (Key::Enter, false, true, false) => Some(Cmd::OpenWith),
                (Key::Enter, false, true, true) => Some(Cmd::CalcAllSizes),
                (Key::M, true, true, false) => Some(Cmd::RestoreMarks),
                (Key::L, true, false, false) => Some(Cmd::ShowLog),
                (Key::Enter, true, false, false) => Some(Cmd::NameToCmdline),
                (Key::Backspace, false, false, false) => {
                    let t = self.active().tab_mut();
                    if t.quick_search.is_empty() {
                        t.go_up(h, d);
                    } else {
                        t.quick_search.pop();
                    }
                    None
                }
                (Key::PageUp, true, false, false) => Some(Cmd::Up),
                (Key::Home, true, false, false) => Some(Cmd::Home),
                (Key::Backslash, true, false, false) => Some(Cmd::Root),
                (Key::Escape, false, false, false) => {
                    let t = self.active().tab_mut();
                    if !t.quick_search.is_empty() {
                        t.quick_search.clear();
                    } else if !t.filter.is_empty() || t.filter_open {
                        t.filter.clear();
                        t.filter_open = false;
                        t.apply_view(d);
                    } else {
                        t.marked.clear();
                    }
                    None
                }
                (Key::Insert, false, false, false) | (Key::Space, false, false, false) => {
                    let t = self.active().tab_mut();
                    if key == Key::Space && !t.quick_search.is_empty() {
                        t.quick_search_push(" ");
                        continue;
                    }
                    let i = t.cursor;
                    if let Some(e) = t.entries.get(i).cloned()
                        && key == Key::Space
                        && e.is_dir
                        && !t.marked.contains(&e.name)
                    {
                        t.calc_dir_size(&e);
                    }
                    t.toggle_mark(i);
                    if key == Key::Insert {
                        t.move_cursor(1);
                    }
                    None
                }
                (Key::F2, false, false, false) | (Key::R, true, false, false) => Some(Cmd::Reload),
                (Key::F3, false, false, false) => Some(Cmd::View),
                (Key::F4, false, false, false) => Some(Cmd::Edit),
                (Key::F4, false, true, false) => Some(Cmd::NewFile),
                (Key::F5, false, false, false) => Some(Cmd::Copy),
                (Key::F5, false, true, false) => Some(Cmd::CopySameDir),
                (Key::F5, false, false, true) => Some(Cmd::Pack),
                (Key::F5, true, true, false) => Some(Cmd::SmartCopy),
                (Key::F6, false, false, false) => Some(Cmd::Move),
                (Key::F6, false, true, false) => Some(Cmd::Rename),
                (Key::F7, false, false, false) => Some(Cmd::Mkdir),
                (Key::F7, false, false, true) => Some(Cmd::Search),
                (Key::F, true, false, false) => Some(Cmd::FtpConnect),
                (Key::F, true, true, false) => Some(Cmd::FtpDisconnect),
                (Key::F8 | Key::Delete, false, false, false) => Some(Cmd::Delete),
                (Key::F8 | Key::Delete, false, true, false) => Some(Cmd::DeletePermanent),
                // macOS: Cmd+Backspace like in Finder.
                (Key::Backspace, true, false, false) => Some(Cmd::Delete),
                (Key::F9, false, false, false) => Some(Cmd::Terminal),
                (Key::F9, false, false, true) => Some(Cmd::Unpack),
                (Key::F9, false, true, true) => Some(Cmd::UnpackSmart),
                (Key::F3, true, false, false) => Some(Cmd::SortName),
                (Key::F4, true, false, false) => Some(Cmd::SortExt),
                (Key::F5, true, false, false) => Some(Cmd::SortDate),
                (Key::F6, true, false, false) => Some(Cmd::SortSize),
                (Key::A, true, false, false) => Some(Cmd::SelectAll),
                (Key::A, true, true, false) => Some(Cmd::DeselectAll),
                (Key::M, true, false, false) => Some(Cmd::MultiRename),
                (Key::Q, true, false, false) => Some(Cmd::QuickView),
                (Key::S, true, false, false) => Some(Cmd::Filter),
                (Key::H, true, false, false) => Some(Cmd::ToggleHidden),
                (Key::T, true, false, false) => Some(Cmd::NewTab),
                (Key::W, true, false, false) => Some(Cmd::CloseTab),
                (Key::U, true, false, false) => Some(Cmd::Swap),
                (Key::D, true, false, false) => Some(Cmd::Hotlist),
                (Key::D, true, true, false) => Some(Cmd::AddHotlist),
                (Key::C, true, true, false) => Some(Cmd::CopyPaths),
                (Key::C, true, false, false) => Some(Cmd::ClipCopy),
                (Key::X, true, false, false) => Some(Cmd::ClipCut),
                (Key::V, true, false, false) => Some(Cmd::ClipPaste),
                (Key::N, true, true, false) => Some(Cmd::CopyNames),
                // "=" needs Shift on many layouts (e.g. German), so Shift is allowed here.
                (Key::Equals, true, _, false) => Some(Cmd::SameDir),
                (Key::G, true, false, false) => Some(Cmd::TakeOtherDir),
                (Key::B, true, true, false) => Some(Cmd::BranchView),
                (Key::Comma, true, false, false) => Some(Cmd::Settings),
                (Key::PageDown, true, false, false) => Some(Cmd::OpenAsArchive),
                // Font size like in browsers (Shift allowed: "+" needs it on some layouts).
                (Key::Plus, true, _, false) => Some(Cmd::FontBigger),
                (Key::Minus, true, false, false) => Some(Cmd::FontSmaller),
                (Key::Num0, true, false, false) => Some(Cmd::FontReset),
                (Key::ArrowDown, false, false, true) => Some(Cmd::History),
                (Key::ArrowLeft, false, false, true) => Some(Cmd::Back),
                (Key::ArrowRight, false, false, true) => Some(Cmd::Forward),
                (Key::ArrowLeft, true, false, false) | (Key::ArrowRight, true, false, false) => {
                    // Open the dir under the cursor in the left/right panel.
                    let target_right = key == Key::ArrowRight;
                    if let Some(e) = self.active_ref().tab().current().cloned()
                        && e.is_dir
                        && let Some(dir) = self.active_ref().tab().loc.dir().map(Path::to_path_buf)
                    {
                        let p = if e.is_parent { dir.parent().map(Path::to_path_buf).unwrap_or(dir) } else { e.path };
                        let panel = if target_right { &mut self.right } else { &mut self.left };
                        panel.tab_mut().navigate(Location::Dir(p), h, d);
                    }
                    None
                }
                (Key::E, true, false, false) => {
                    self.focus_cmdline = true;
                    None
                }
                _ => None,
            };
            if let Some(cmd) = cmd {
                self.run(cmd, ctx);
            }
        }

        // Typed characters: quick search, or +/-/* selection shortcuts.
        for t in texts {
            let tab = self.active().tab_mut();
            if tab.quick_search.is_empty() {
                match t.as_str() {
                    " " => continue,
                    "+" => {
                        self.run(Cmd::SelectPattern, ctx);
                        continue;
                    }
                    "-" => {
                        self.run(Cmd::DeselectPattern, ctx);
                        continue;
                    }
                    "*" => {
                        self.run(Cmd::Invert, ctx);
                        continue;
                    }
                    _ => {}
                }
            }
            let tab = self.active().tab_mut();
            tab.quick_search_push(&t);
        }
    }

    fn open_entry(&mut self, idx: usize, ctx: &egui::Context) {
        let (h, d) = (self.cfg.show_hidden, self.cfg.dirs_first);
        let loc = &self.active_ref().tab().loc;
        if (loc.ftp().is_some() || matches!(loc, Location::Archive { .. }))
            && let Some(e) = self.active_ref().tab().entries.get(idx).cloned()
            && !e.is_dir
            && !e.is_link
            && !e.is_parent
        {
            self.active().tab_mut().cursor = idx;
            self.run(Cmd::OpenDefault, ctx);
            return;
        }
        if let Some(file) = self.active().tab_mut().enter(idx, h, d)
            && let Err(e) = fsutil::open_default(&file)
        {
            self.notify(e, true);
        }
    }

    // ------------------------------------------------------------------------
    // UI pieces
    // ------------------------------------------------------------------------

    fn menu_bar(&mut self, ui: &mut egui::Ui) -> Option<Cmd> {
        let mut cmd = None;
        egui::MenuBar::new().ui(ui, |ui| {
            let mut item = |ui: &mut egui::Ui, label: &str, sc: &str, c: Cmd| {
                if ui.add(egui::Button::new(label).shortcut_text(crate::i18n::keys(sc))).clicked() {
                    cmd = Some(c);
                    ui.close();
                }
            };
            ui.menu_button(l!("Dateien", "Files"), |ui| {
                item(ui, l!("Ansehen", "View"), "F3", Cmd::View);
                item(ui, l!("Bearbeiten", "Edit"), "F4", Cmd::Edit);
                item(ui, l!("Neue Datei", "New file"), "Shift+F4", Cmd::NewFile);
                item(ui, l!("Öffnen mit Standardprogramm", "Open with default application"), "", Cmd::OpenDefault);
                item(ui, l!("Öffnen mit…", "Open with…"), "Shift+Enter", Cmd::OpenWith);
                ui.separator();
                item(ui, l!("Ausschneiden", "Cut"), "Strg+X", Cmd::ClipCut);
                item(ui, l!("In Zwischenablage kopieren", "Copy to clipboard"), "Strg+C", Cmd::ClipCopy);
                item(ui, l!("Einfügen", "Paste"), "Strg+V", Cmd::ClipPaste);
                ui.separator();
                item(ui, l!("Kopieren nach…", "Copy to…"), "F5", Cmd::Copy);
                item(ui, l!("Verschieben nach…", "Move to…"), "F6", Cmd::Move);
                item(ui, l!("Smart kopieren (nur Dateien, ohne Ordner)…", "Smart copy (files only, no folders)…"), "Strg+Shift+F5", Cmd::SmartCopy);
                item(ui, l!("Umbenennen", "Rename"), "Shift+F6", Cmd::Rename);
                item(ui, l!("Mehrfach-Umbenennen", "Multi-rename"), "Strg+M", Cmd::MultiRename);
                item(ui, l!("Löschen (Papierkorb)", "Delete (trash)"), "F8", Cmd::Delete);
                item(ui, l!("Endgültig löschen", "Delete permanently"), "Shift+F8", Cmd::DeletePermanent);
                ui.separator();
                item(ui, l!("Packen (ZIP, 7z, TAR …)", "Pack (ZIP, 7z, TAR …)"), "Alt+F5", Cmd::Pack);
                item(ui, l!("Entpacken nach…", "Unpack to…"), "Alt+F9", Cmd::Unpack);
                item(ui, l!("Hier entpacken", "Unpack here"), "", Cmd::UnpackHere);
                item(ui, l!("Smart hier entpacken", "Smart unpack here"), "Alt+Shift+F9", Cmd::UnpackSmart);
                ui.separator();
                item(ui, l!("Dateien vergleichen (Inhalt)", "Compare files (content)"), "", Cmd::CompareFiles);
                item(ui, l!("Eigenschaften", "Properties"), "Alt+Enter", Cmd::Properties);
                item(ui, l!("Beenden", "Exit"), "", Cmd::Exit);
            });
            ui.menu_button(l!("Markieren", "Mark"), |ui| {
                item(ui, l!("Gruppe markieren", "Select group"), "+", Cmd::SelectPattern);
                item(ui, l!("Gruppe abwählen", "Deselect group"), "-", Cmd::DeselectPattern);
                item(ui, l!("Alles markieren", "Select all"), "Strg+A", Cmd::SelectAll);
                item(ui, l!("Alles abwählen", "Deselect all"), "Strg+Shift+A", Cmd::DeselectAll);
                item(ui, l!("Markierung umkehren", "Invert selection"), "*", Cmd::Invert);
                item(ui, l!("Letzte Markierung wiederherstellen", "Restore last selection"), "Strg+Shift+M", Cmd::RestoreMarks);
                ui.separator();
                item(ui, l!("Pfade kopieren", "Copy paths"), "Strg+Shift+C", Cmd::CopyPaths);
                item(ui, l!("Namen kopieren", "Copy names"), "Strg+Shift+N", Cmd::CopyNames);
                ui.separator();
                item(ui, l!("Ordner vergleichen", "Compare folders"), "", Cmd::CompareDirs);
            });
            ui.menu_button(l!("Befehle", "Commands"), |ui| {
                item(ui, l!("Dateien suchen", "Find files"), "Alt+F7", Cmd::Search);
                item(ui, l!("Neuer Ordner", "New folder"), "F7", Cmd::Mkdir);
                item(ui, l!("Verzeichnisse synchronisieren…", "Synchronize folders…"), "", Cmd::SyncDirs);
                item(ui, l!("Terminal hier öffnen", "Open terminal here"), "F9", Cmd::Terminal);
                item(ui, l!("Alle Ordnergrößen berechnen", "Calculate all folder sizes"), "Alt+Shift+Enter", Cmd::CalcAllSizes);
                item(ui, l!("Protokoll der Vorgänge", "Operations log"), "Strg+L", Cmd::ShowLog);
                ui.separator();
                item(ui, l!("Ordner-Favoriten", "Favourite folders"), "Strg+D", Cmd::Hotlist);
                item(ui, l!("Zu Favoriten hinzufügen", "Add to favourites"), "Strg+Shift+D", Cmd::AddHotlist);
                item(ui, l!("Verlauf", "History"), "Alt+↓", Cmd::History);
                ui.separator();
                item(ui, l!("Panels tauschen", "Swap panels"), "Strg+U", Cmd::Swap);
                item(ui, l!("Ordner vom anderen Panel übernehmen", "Take folder from the other panel"), "Strg+G", Cmd::TakeOtherDir);
                item(ui, l!("Ziel = Quelle (anderes Panel hierher)", "Target = source (other panel comes here)"), "Strg+=", Cmd::SameDir);
            });
            ui.menu_button(l!("Netz", "Net"), |ui| {
                item(ui, l!("Server verbinden (FTP/SFTP)…", "Connect to server (FTP/SFTP)…"), "Strg+F", Cmd::FtpConnect);
                item(ui, l!("Verbindung trennen", "Disconnect"), "Strg+Shift+F", Cmd::FtpDisconnect);
            });
            ui.menu_button(l!("Ansicht", "View"), |ui| {
                item(ui, l!("Schnellansicht", "Quick view"), "Strg+Q", Cmd::QuickView);
                if ui.checkbox(&mut self.cfg.thumbnails, l!("Vorschaubilder für Fotos", "Thumbnails for pictures")).clicked()
                    | ui.checkbox(&mut self.cfg.ext_column, l!("Endung in eigener Spalte", "Extension in its own column")).clicked()
                    | ui.checkbox(&mut self.cfg.single_panel, l!("Nur ein Panel (Tab wechselt)", "One panel only (Tab switches)")).clicked()
                {
                    ui.close();
                }
                ui.separator();
                item(ui, l!("Schnellfilter", "Quick filter"), "Strg+S", Cmd::Filter);
                item(ui, l!("Versteckte Dateien", "Hidden files"), "Strg+H", Cmd::ToggleHidden);
                item(ui, l!("Branch-View (alle Unterordner)", "Branch view (all subfolders)"), "Strg+Shift+B", Cmd::BranchView);
                ui.menu_button(l!("Schriftgröße", "Font size"), |ui| {
                    item(ui, l!("Größer", "Bigger"), "Strg++", Cmd::FontBigger);
                    item(ui, l!("Kleiner", "Smaller"), "Strg+-", Cmd::FontSmaller);
                    item(ui, l!("Normal (100 %)", "Normal (100 %)"), "Strg+0", Cmd::FontReset);
                    ui.separator();
                    ui.checkbox(&mut self.cfg.auto_scale, l!("An Bildschirm anpassen", "Adapt to screen"))
                        .on_hover_text(l!("Auf großen, hochauflösenden Monitoren, die das System nicht selbst skaliert (z. B. 4K bei 100 %), wird alles passend vergrößert", "On big high-resolution monitors the system doesn't scale itself (e.g. 4K at 100 %) everything is enlarged to match"));
                    ui.label(RichText::new(l!("Auch: Strg + Mausrad", "Also: Ctrl + mouse wheel")).small().weak());
                });
                ui.menu_button(l!("Laufwerksleiste", "Drive bar"), |ui| {
                    use crate::config::DriveBar;
                    for (mode, label) in [
                        (DriveBar::Both, l!("Knöpfe + Dropdown", "Buttons + dropdown")),
                        (DriveBar::Buttons, l!("Nur Knöpfe", "Buttons only")),
                        (DriveBar::Dropdown, l!("Nur Dropdown", "Dropdown only")),
                    ] {
                        if ui.radio_value(&mut self.cfg.drive_bar, mode, label).clicked() {
                            ui.close();
                        }
                    }
                });
                ui.separator();
                item(ui, l!("Nach Name", "By name"), "Strg+F3", Cmd::SortName);
                item(ui, l!("Nach Erweiterung", "By extension"), "Strg+F4", Cmd::SortExt);
                item(ui, l!("Nach Datum", "By date"), "Strg+F5", Cmd::SortDate);
                item(ui, l!("Nach Größe", "By size"), "Strg+F6", Cmd::SortSize);
                ui.separator();
                item(ui, l!("Neuer Tab", "New tab"), "Strg+T", Cmd::NewTab);
                item(ui, l!("Tab schließen", "Close tab"), "Strg+W", Cmd::CloseTab);
                item(ui, l!("Neu einlesen", "Reload"), "Strg+R", Cmd::Reload);
            });
            ui.menu_button(l!("Konfiguration", "Configuration"), |ui| {
                item(ui, l!("Einstellungen…", "Settings…"), "Strg+,", Cmd::Settings);
            });
            ui.menu_button(l!("Hilfe", "Help"), |ui| {
                item(ui, l!("Tastenkürzel", "Keyboard shortcuts"), "", Cmd::Keys);
                item(ui, l!("Nach Updates suchen…", "Check for updates…"), "", Cmd::CheckUpdates);
                item(ui, l!("Über", "About"), "", Cmd::About);
            });
        });
        cmd
    }

    fn toolbar(&mut self, ui: &mut egui::Ui) -> Option<Cmd> {
        let mut cmd = None;
        ui.horizontal(|ui| {
            let mut b = |ui: &mut egui::Ui, icon: &str, tip: &str, c: Cmd| {
                if ui.add(egui::Button::new(RichText::new(icon).size(16.0)).frame(false)).on_hover_text(tip).clicked() {
                    cmd = Some(c);
                }
            };
            b(ui, "🔄", l!("Neu einlesen (Strg+R)", "Reload (Ctrl+R)"), Cmd::Reload);
            ui.separator();
            b(ui, "⬅", l!("Zurück (Alt+←)", "Back (Alt+←)"), Cmd::Back);
            b(ui, "➡", l!("Vor (Alt+→)", "Forward (Alt+→)"), Cmd::Forward);
            b(ui, "⬆", l!("Übergeordneter Ordner (Backspace)", "Parent folder (Backspace)"), Cmd::Up);
            ui.separator();
            b(ui, "👁", l!("Schnellansicht (Strg+Q)", "Quick view (Ctrl+Q)"), Cmd::QuickView);
            b(ui, "🕶", l!("Versteckte Dateien (Strg+H)", "Hidden files (Ctrl+H)"), Cmd::ToggleHidden);
            b(ui, "⛃", l!("Schnellfilter (Strg+S)", "Quick filter (Ctrl+S)"), Cmd::Filter);
            ui.separator();
            b(ui, "🔍", l!("Dateien suchen (Alt+F7)", "Find files (Alt+F7)"), Cmd::Search);
            b(ui, "✏", l!("Mehrfach-Umbenennen (Strg+M)", "Multi-rename (Ctrl+M)"), Cmd::MultiRename);
            b(ui, "⚖", l!("Ordner vergleichen", "Compare folders"), Cmd::CompareDirs);
            b(ui, "🔃", l!("Verzeichnisse synchronisieren", "Synchronize folders"), Cmd::SyncDirs);
            b(ui, "📦", l!("Packen (Alt+F5)", "Pack (Alt+F5)"), Cmd::Pack);
            b(ui, "📂", l!("Entpacken (Alt+F9)", "Unpack (Alt+F9)"), Cmd::Unpack);
            ui.separator();
            b(ui, "🌐", l!("Server verbinden – FTP/SFTP (Strg+F)", "Connect to server – FTP/SFTP (Ctrl+F)"), Cmd::FtpConnect);
            ui.separator();
            b(ui, "⭐", l!("Favoriten (Strg+D)", "Favourites (Ctrl+D)"), Cmd::Hotlist);
            b(ui, "🕘", l!("Verlauf (Alt+↓)", "History (Alt+↓)"), Cmd::History);
            b(ui, "↔", l!("Panels tauschen (Strg+U)", "Swap panels (Ctrl+U)"), Cmd::Swap);
            b(ui, "🖳", "Terminal (F9)", Cmd::Terminal);
            ui.separator();
            b(ui, "A-", l!("Schrift kleiner (Strg+-)", "Smaller font (Ctrl+-)"), Cmd::FontSmaller);
            b(ui, "A+", l!("Schrift größer (Strg++)", "Bigger font (Ctrl++)"), Cmd::FontBigger);
            b(ui, "⚙", l!("Einstellungen", "Settings"), Cmd::Settings);
        });
        cmd
    }

    fn fkey_bar(&mut self, ui: &mut egui::Ui) -> Option<Cmd> {
        let mut cmd = None;
        let buttons = [
            (l!("F3 Ansehen", "F3 View"), Cmd::View),
            (l!("F4 Bearbeiten", "F4 Edit"), Cmd::Edit),
            (l!("F5 Kopieren", "F5 Copy"), Cmd::Copy),
            (l!("F6 Verschieben", "F6 Move"), Cmd::Move),
            (l!("F7 Neuer Ordner", "F7 New folder"), Cmd::Mkdir),
            (l!("F8 Löschen", "F8 Delete"), Cmd::Delete),
            ("F9 Terminal", Cmd::Terminal),
            (l!("Beenden", "Exit"), Cmd::Exit),
        ];
        let font = egui::TextStyle::Button.resolve(ui.style());
        ui.columns(buttons.len(), |cols| {
            for (i, (label, c)) in buttons.iter().enumerate() {
                let col = &mut cols[i];
                // Not enough room for "F5 Kopieren": just the key, the rest on hover.
                let room = col.available_width() - 2.0 * col.spacing().button_padding.x;
                let fits = col.painter().layout_no_wrap(label.to_string(), font.clone(), egui::Color32::WHITE).size().x <= room;
                let short = label.split(' ').next().unwrap_or(label);
                let text = if fits || !short.starts_with('F') || short.len() > 3 { *label } else { short };
                let mut r = col.add_sized([col.available_width(), 22.0], egui::Button::new(text).truncate());
                if text != *label {
                    r = r.on_hover_text(*label);
                }
                if r.clicked() {
                    cmd = Some(*c);
                }
            }
        });
        cmd
    }

    /// Everything currently running in the background, for the status corner.
    fn busy_reasons(&self) -> Vec<String> {
        let mut v = Vec::new();
        let tabs = [self.left.tab(), self.right.tab()];
        if tabs.iter().any(|t| t.loading) {
            v.push(l!("Lade Verzeichnis", "Loading folder").to_string());
        }
        if tabs.iter().any(|t| !t.sizing.is_empty()) {
            v.push(l!("Berechne Ordnergröße", "Calculating folder size").into());
        }
        if self.ftp_connecting.is_some() || self.smb_mounting.is_some() {
            v.push(l!("Verbinde mit Server", "Connecting to server").into());
        }
        if !self.ftp_ops.is_empty() {
            v.push(l!("Server-Aktion", "Server action").into());
        }
        if let Some(j) = &self.job {
            v.push(lf!("{} läuft", "{} running", j.kind.title()));
        }
        if self.search.is_running() {
            v.push(l!("Suche läuft", "Search running").into());
        }
        v
    }

    fn command_line(&mut self, ui: &mut egui::Ui) {
        let busy = self.busy_reasons();
        ui.horizontal(|ui| {
            let dir = self.active_dir();
            ui.label(RichText::new(format!("{}>", dir.to_string_lossy())).monospace());
            let id = egui::Id::new("cmdline");
            let r = ui
                .with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if self.job_hidden && let Some(j) = &self.job {
                        let p = j.progress.lock().unwrap();
                        let pct = (p.bytes_done * 100).checked_div(p.bytes_total).or_else(|| (p.files_done * 100).checked_div(p.files_total)).unwrap_or(0);
                        drop(p);
                        if ui.small_button(format!("▲ {} {pct} %", j.kind.title())).on_hover_text(l!("Fortschrittsfenster wieder zeigen", "Show the progress window again")).clicked() {
                            self.job_hidden = false;
                        }
                    }
                    if !busy.is_empty() {
                        ui.label(RichText::new(format!("{}…", busy.join(" · "))).small());
                        ui.spinner();
                        ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
                    }
                    ui.add(
                        egui::TextEdit::singleline(&mut self.cmdline)
                            .id(id)
                            .font(egui::TextStyle::Monospace)
                            .hint_text(l!("Befehl (Enter = ausführen, cd <pfad> wechselt Ordner)", "Command (Enter = run, cd <path> changes folder)"))
                            .desired_width(f32::INFINITY),
                    )
                })
                .inner;
            if self.focus_cmdline {
                r.request_focus();
                self.focus_cmdline = false;
            }
            if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                let line = std::mem::take(&mut self.cmdline);
                let line = line.trim();
                if let Some(rest) = line.strip_prefix("cd") .filter(|r| r.is_empty() || r.starts_with(' ')) {
                    let rest = rest.trim();
                    let target = if rest.is_empty() {
                        dirs::home_dir().unwrap_or_else(|| "/".into())
                    } else {
                        let p = PathBuf::from(panel::expand_tilde(rest));
                        if p.is_absolute() { p } else { dir.join(p) }
                    };
                    match target.canonicalize() {
                        Ok(p) if p.is_dir() => self.navigate_active(Location::Dir(p)),
                        _ => self.notify(lf!("Ordner nicht gefunden: {}", "Folder not found: {}", target.to_string_lossy()), true),
                    }
                } else if !line.is_empty() {
                    match fsutil::run_shell(line, &dir) {
                        Ok(()) => self.notify(lf!("Gestartet: {line}", "Started: {line}"), false),
                        Err(e) => self.notify(e, true),
                    }
                }
            }
        });
    }

    /// The operations log (Ctrl+L): newest first, errors can be unfolded.
    fn log_window(&mut self, ctx: &egui::Context) {
        if !self.log_open {
            return;
        }
        let mut open = true;
        let mut clear = false;
        let records = crate::oplog::records();
        egui::Window::new(l!("Protokoll der Vorgänge", "Operations log"))
            .id(egui::Id::new("oplog_window"))
            .open(&mut open)
            .default_size([720.0, 420.0])
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(lf!("{} Einträge", "{} entries", records.len())).weak());
                    if ui.button(l!("Leeren", "Clear")).clicked() {
                        clear = true;
                    }
                    if let Some(f) = crate::oplog::file() {
                        ui.add(egui::Label::new(RichText::new(f.to_string_lossy()).small().weak()).truncate());
                    }
                });
                ui.separator();
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    if records.is_empty() {
                        ui.label(RichText::new(l!("Noch nichts kopiert, verschoben oder gelöscht.", "Nothing copied, moved or deleted yet.")).weak());
                    }
                    for (i, r) in records.iter().enumerate().rev() {
                        let color = if r.ok { ui.visuals().text_color() } else { egui::Color32::from_rgb(200, 60, 60) };
                        let to = if r.dest.is_empty() { String::new() } else { format!(" → {}", r.dest) };
                        let line = format!("{}  {} – {}: {}{to}", r.time, r.title, r.result, r.what);
                        if r.errors.is_empty() {
                            ui.add(egui::Label::new(RichText::new(line).color(color)).truncate());
                        } else {
                            egui::CollapsingHeader::new(RichText::new(line).color(color)).id_salt(("oplog", i)).show(ui, |ui| {
                                for e in &r.errors {
                                    ui.label(RichText::new(e).small());
                                }
                            });
                        }
                    }
                });
            });
        if clear {
            crate::oplog::clear();
        }
        self.log_open = open;
    }

    fn job_window(&mut self, ctx: &egui::Context) {
        let Some(job) = &self.job else { return };
        let (finished, errors, no_trash) = {
            let p = job.progress.lock().unwrap();
            (p.finished, p.errors.clone(), p.no_trash.clone())
        };
        if finished {
            let title = job.kind.title();
            // Like Total Commander: what was copied, packed, … is no longer
            // marked afterwards. After an error or a cancel the marks stay,
            // so the operation can simply be repeated.
            let cancelled = job.cancel.load(std::sync::atomic::Ordering::Relaxed);
            let done = errors.is_empty() && !cancelled;
            // Downloads for F3/F4 are no operations of their own.
            if self.after_job.is_none() {
                crate::oplog::add(crate::oplog::Record {
                    title: title.to_string(),
                    what: crate::oplog::describe(&job.sources),
                    dest: job.dest.to_string_lossy().into_owned(),
                    result: if cancelled {
                        l!("abgebrochen", "cancelled").to_string()
                    } else if errors.is_empty() {
                        l!("fertig", "done").to_string()
                    } else {
                        lf!("{} Fehler", "{} error(s)", errors.len())
                    },
                    ok: done,
                    errors: errors.clone(),
                    ..Default::default()
                });
            }
            let sources = if done { self.job.take().map(|j| j.sources).unwrap_or_default() } else { Vec::new() };
            self.job = None;
            self.job_hidden &= !self.job_queue.is_empty();
            self.unmark(&sources);
            self.reload_all();
            let after = self.after_job.take();
            // Next one from the queue.
            if let Some(q) = self.job_queue.pop_front() {
                self.after_job = q.after;
                let hidden = self.job_hidden;
                self.launch(q.kind, q.sources, q.dest, ctx, q.policy);
                self.job_hidden = hidden;
            }
            if !no_trash.is_empty() && errors.is_empty() {
                // Nothing was deleted there: ask whether to delete for good.
                self.open_dialog(Dialog::Delete { paths: no_trash, permanent: true, ftp: None, archive: None, no_trash: true });
                return;
            }
            if self.sync.open && !self.sync.is_scanning() {
                self.sync.start_scan(); // show the result of a synchronisation
            }
            if errors.is_empty() {
                match after {
                    Some(AfterJob::View(p)) => self.open_viewer(&p),
                    Some(AfterJob::Open(p)) => {
                        if let Err(e) = fsutil::open_default(&p) {
                            self.notify(e, true);
                        }
                    }
                    Some(AfterJob::Edit { local, conn, remote }) => {
                        match fsutil::open_with(&self.cfg.editor, &local) {
                            Ok(()) => {
                                let mtime = std::fs::metadata(&local).and_then(|m| m.modified()).ok();
                                self.ftp_edits.retain(|e| e.local != local);
                                self.ftp_edits.push(FtpEdit { local, conn, remote, mtime });
                                self.notify(l!("Nach dem Speichern wird angeboten, die Datei wieder hochzuladen", "After saving you will be offered to upload the file again"), false);
                            }
                            Err(e) => self.notify(format!("Editor: {e}"), true),
                        }
                    }
                    None => self.notify(lf!("{title}: fertig", "{title}: done"), false),
                }
            } else {
                self.open_dialog(Dialog::Message {
                    title: lf!("{title}: {} Fehler", "{title}: {} error(s)", errors.len()),
                    text: errors.join("\n"),
                });
            }
            return;
        }
        let job = self.job.as_ref().unwrap();
        let p = job.progress.lock().unwrap();
        let question = p.question.clone();
        let space_question = p.space_question;
        let paused = job.paused.load(std::sync::atomic::Ordering::Relaxed);
        let mut hide = false;
        let queued: Vec<&'static str> = self.job_queue.iter().map(|q| q.kind.title()).collect();
        let mut drop_queue = false;
        // Can be moved (and folded up) so it doesn't cover the panels.
        // Questions always come to the front, also for a job in the background.
        if !self.job_hidden || question.is_some() || space_question.is_some() {
        egui::Window::new(job.kind.title())
            .id(egui::Id::new("job_window"))
            .collapsible(true)
            .resizable(false)
            .default_width(460.0)
            .default_pos(ctx.content_rect().center())
            .pivot(egui::Align2::CENTER_CENTER)
            .show(ctx, |ui| {
                let counting = p.files_total == 0 && p.bytes_total == 0;
                if counting {
                    // The worker first walks the sources to know the totals.
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(l!("Dateien werden ermittelt…", "Collecting files…"));
                    });
                } else {
                    ui.add(egui::Label::new(RichText::new(&p.current).small()).truncate());
                }
                let frac = if p.bytes_total > 0 {
                    p.bytes_done as f32 / p.bytes_total as f32
                } else if p.files_total > 0 {
                    p.files_done as f32 / p.files_total as f32
                } else {
                    0.0
                };
                // Animated bar: visibly alive even when one big file takes a while.
                ui.add(egui::ProgressBar::new(frac).show_percentage().animate(!paused));
                if paused {
                    ui.label(RichText::new(l!("⏸ Pausiert", "⏸ Paused")).strong());
                }
                let secs = job.started.elapsed().as_secs();
                let speed = if secs > 0 { p.bytes_done / secs } else { 0 };
                ui.label(lf!("{} / {} Dateien · {} / {} · {}:{:02} · {}/s", "{} / {} files · {} / {} · {}:{:02} · {}/s",
                    p.files_done,
                    p.files_total,
                    fsutil::format_size_short(p.bytes_done),
                    fsutil::format_size_short(p.bytes_total),
                    secs / 60,
                    secs % 60,
                    fsutil::format_size_short(speed)
                ));
                if !queued.is_empty() {
                    ui.separator();
                    ui.label(RichText::new(lf!("Danach in der Warteschlange: {}", "Queued next: {}", queued.join(", "))).small());
                }
                ui.horizontal(|ui| {
                    if ui.button(l!("Abbrechen", "Cancel")).clicked() {
                        job.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                        let _ = job.answer_tx.send(crate::ops::OverwriteAnswer::Cancel);
                    }
                    let label = if paused { l!("Fortsetzen", "Resume") } else { l!("Pause", "Pause") };
                    if ui.button(label).clicked() {
                        job.paused.store(!paused, std::sync::atomic::Ordering::Relaxed);
                    }
                    if ui.button(l!("Im Hintergrund", "In background")).on_hover_text(l!("Fenster wegräumen – der Vorgang läuft weiter (unten rechts wieder einblenden)", "Put the window away – the operation goes on (bring it back at the bottom right)")).clicked() {
                        hide = true;
                    }
                    if !queued.is_empty() && ui.button(l!("Warteschlange leeren", "Clear queue")).clicked() {
                        drop_queue = true;
                    }
                });
            });
        }
        drop(p);
        if let Some((src, dst)) = question {
            crate::dialogs::overwrite_modal(ctx, &src, &dst, &job.answer_tx);
        } else if let Some((needed, free)) = space_question {
            crate::dialogs::space_modal(ctx, needed, free, &job.answer_tx);
        }
        if drop_queue {
            self.job_queue.clear();
        }
        if hide {
            self.job_hidden = true;
        }
    }

    fn handle_panel_actions(&mut self, actions: Vec<PanelAction>, right: bool, ctx: &egui::Context) {
        let (h, d) = (self.cfg.show_hidden, self.cfg.dirs_first);
        for a in actions {
            self.right_active = right;
            match a {
                PanelAction::Activate => {}
                PanelAction::CancelLoading => self.active().tab_mut().cancel_loading(h, d),
                PanelAction::Open(i) => self.open_entry(i, ctx),
                PanelAction::Navigate(loc) => self.active().tab_mut().navigate(loc, h, d),
                PanelAction::Cmd(Cmd::OpenDefault) => {
                    // l!("Öffnen", "Open") in the menu = Enter (folders, archives, remote files).
                    let i = self.active_ref().tab().cursor;
                    self.open_entry(i, ctx);
                }
                PanelAction::Cmd(c) => self.run(c, ctx),
                PanelAction::RenameTo { from, name } => {
                    let ftp = self.active_ref().tab().loc.ftp().map(|(id, _)| id);
                    self.rename_entry(&from, &name, ftp);
                }
                PanelAction::Drop { from_right, target, is_move } => {
                    // The dragged files are the source panel's selection.
                    self.right_active = from_right;
                    let sources: Vec<PathBuf> = self.active_ref().tab().selection().into_iter().map(|e| e.path).collect();
                    let into_itself = sources.iter().any(|s| target.dir().is_some_and(|t| t.starts_with(s)) || target == Location::Dir(s.clone()));
                    let same_place = self.active_ref().tab().loc == target;
                    if !sources.is_empty() && !into_itself && !same_place {
                        self.prepare_copy_move_to(if is_move { Cmd::Move } else { Cmd::Copy }, target);
                    }
                }
                PanelAction::OpenWith(app) => {
                    let files = self.open_with_files();
                    if let Err(e) = crate::openwith::launch(&app, &files) {
                        self.notify(e, true);
                    }
                }
                PanelAction::NewTab => self.run(Cmd::NewTab, ctx),
                PanelAction::CloseTab(i) => {
                    let p = self.active();
                    if p.tabs.len() > 1 {
                        p.tabs.remove(i);
                        if p.active >= i && p.active > 0 {
                            p.active -= 1;
                        }
                    }
                }
            }
        }
    }

    /// Switch the UI language when the setting changed (takes effect immediately).
    fn apply_language(&mut self) {
        if self.applied_language != Some(self.cfg.language) {
            self.applied_language = Some(self.cfg.language);
            crate::i18n::apply(self.cfg.language);
        }
    }

    /// Saved network drives and servers marked "connect at start": connect
    /// them in the background. Folders on them that were open last time
    /// appear as soon as the drive is there.
    pub fn auto_connect_sites(&mut self) {
        let sites: Vec<remote::Site> = self.cfg.sites.iter().filter(|s| s.auto() && !s.host.trim().is_empty()).cloned().collect();
        for site in sites {
            self.spawn_ftp_op(move || {
                let r = remote::auto_connect(&site);
                fsutil::wake_ui();
                r
            });
        }
    }

    pub fn start_update_check(&mut self, manual: bool) {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(crate::update::check());
            fsutil::wake_ui();
        });
        self.update_check = Some((manual, rx));
    }

    fn poll_update(&mut self, ctx: &egui::Context) {
        if let Some((manual, rx)) = &self.update_check {
            let manual = *manual;
            match rx.try_recv() {
                Ok(result) => {
                    self.update_check = None;
                    match result {
                        Ok(Some(rel)) if manual || rel.version() != self.cfg.skipped_version => self.pending_update = Some(rel),
                        Ok(_) if manual => self.notify(
                            lf!("MieryCommander {} ist aktuell", "MieryCommander {} is up to date", env!("CARGO_PKG_VERSION")),
                            false,
                        ),
                        Err(e) if manual => self.notify(e, true),
                        _ => {}
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => ctx.request_repaint_after(std::time::Duration::from_millis(250)),
                Err(_) => self.update_check = None,
            }
        }
        if self.dialog.is_none()
            && let Some(release) = self.pending_update.take()
        {
            let kind = crate::update::install_kind();
            self.open_dialog(Dialog::Update { release, kind, state: crate::dialogs::UpdateState::Idle });
        }
    }

    /// Font size × automatic scale for big monitors; Ctrl+mouse wheel zooms too.
    fn apply_zoom(&mut self, ctx: &egui::Context) {
        if self.dialog.is_none() && self.viewers.is_empty() {
            let (zoom, ctrl) = ctx.input(|i| (i.zoom_delta(), i.modifiers.command));
            if ctrl && (zoom - 1.0).abs() > 0.001 {
                self.cfg.font_scale = (self.cfg.font_scale * zoom).clamp(FONT_MIN, FONT_MAX);
            }
        }
        // egui reports the monitor size divided by the zoom of an earlier
        // frame; measuring it again after every zoom change would feed back
        // into itself and flicker. So it is measured once per system scale
        // factor – while our zoom is unchanged – and then kept.
        let (monitor, native) = ctx.input(|i| (i.viewport().monitor_size, i.viewport().native_pixels_per_point));
        if let (Some(m), Some(n)) = (monitor, native)
            && self.auto_factor.is_none_or(|(old, _)| (old - n).abs() > 0.001)
            && (self.applied_zoom == 0.0 || (ctx.zoom_factor() - self.applied_zoom).abs() < 0.001)
        {
            // A system that already scales (e.g. 150 %) has chosen the size itself.
            let f = if n > 1.05 { 1.0 } else { auto_scale(m * ctx.zoom_factor()) };
            self.auto_factor = Some((n, f));
        }
        let auto = match self.auto_factor {
            Some((_, f)) if self.cfg.auto_scale => f,
            _ => 1.0,
        };
        let target = (self.cfg.font_scale.clamp(FONT_MIN, FONT_MAX) * auto * 100.0).round() / 100.0;
        if (target - self.applied_zoom).abs() > 0.001 {
            self.applied_zoom = target;
            ctx.set_zoom_factor(target);
        }
    }

    fn apply_theme(&mut self, ctx: &egui::Context) {
        if self.applied_theme == Some(self.cfg.theme) {
            return;
        }
        self.applied_theme = Some(self.cfg.theme);
        ctx.set_theme(match self.cfg.theme {
            ThemeChoice::System => egui::ThemePreference::System,
            ThemeChoice::Light => egui::ThemePreference::Light,
            ThemeChoice::Dark => egui::ThemePreference::Dark,
        });
    }

    fn handle_dropped_files(&mut self, ctx: &egui::Context) {
        let (files, pos) = ctx.input(|i| {
            (
                i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty()).collect::<Vec<_>>(),
                i.pointer.hover_pos(),
            )
        });
        if files.is_empty() {
            return;
        }
        if let Some(p) = pos {
            if self.panel_rects[0].contains(p) {
                self.right_active = false;
            } else if self.panel_rects[1].contains(p) {
                self.right_active = true;
            }
        }
        let loc = self.active_ref().tab().loc.clone();
        if let Some(dir) = loc.dir() {
            self.open_dialog(Dialog::CopyMove {
                is_move: false,
                sources: files,
                target: format!("{}/", dir.to_string_lossy()),
                mode: CopyMode::Local,
            });
        } else if let Some((id, path)) = loc.ftp() {
            self.open_dialog(Dialog::CopyMove {
                is_move: false,
                sources: files,
                target: format!("{}/", path.trim_end_matches('/')),
                mode: CopyMode::Upload { conn: id },
            });
        }
    }
}

const FONT_MIN: f32 = 0.6;
const FONT_MAX: f32 = 2.5;

/// Ctrl+Plus / Ctrl+Minus: next font size in 10 % steps.
/// Narrower than this, the window shows one panel at a time.
const SINGLE_PANEL_BELOW: f32 = 560.0;

pub fn step_font(scale: f32, dir: i32) -> f32 {
    let steps = (scale * 10.0).round() as i32 + dir;
    (steps as f32 / 10.0).clamp(FONT_MIN, FONT_MAX)
}

/// Extra scale for big screens the system doesn't scale: a 4K monitor at
/// 100 % has about twice the points of a Full-HD one, so text would be tiny.
/// `size` is the monitor size in the system's points.
pub fn auto_scale(size: egui::Vec2) -> f32 {
    let f = (size.x / 2200.0).min(size.y / 1240.0).clamp(1.0, 2.0);
    (f * 20.0).round() / 20.0
}

impl eframe::App for MieryApp {
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        if !self.keyboard_for_panels(ctx) {
            return;
        }
        // Take keyboard input away from egui so Tab/arrows drive the panels
        // instead of moving widget focus.
        // Ctrl (Cmd on macOS) is implied by these events; Shift tells Ctrl+Shift+C apart.
        let mut mods = Modifiers::COMMAND;
        mods.shift = ctx.input(|i| i.modifiers.shift);
        raw.events.retain(|e| match e {
            // The windowing layer turns Ctrl+C/X/V into these events.
            Event::Copy => {
                self.keys.push((Key::C, mods));
                false
            }
            Event::Cut => {
                self.keys.push((Key::X, mods));
                false
            }
            Event::Paste(_) => {
                self.keys.push((Key::V, mods));
                false
            }
            // …and may also send the key itself: ignore that to avoid doing it twice.
            Event::Key { key: Key::C | Key::X | Key::V, modifiers, .. } if modifiers.command => false,
            Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } => {
                self.keys.push((*key, *modifiers));
                false
            }
            Event::Text(t) => {
                self.texts.push(t.clone());
                false
            }
            _ => true,
        });
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        // Panel sizes are only known after a frame; settle the layout right away.
        if self.startup_frames < 3 {
            self.startup_frames += 1;
            ctx.request_repaint();
        }
        self.apply_language();
        self.apply_theme(&ctx);
        self.apply_zoom(&ctx);
        self.handle_keys(&ctx);
        self.handle_dropped_files(&ctx);
        self.poll_ftp(&ctx);
        self.poll_update(&ctx);

        let (h, d) = (self.cfg.show_hidden, self.cfg.dirs_first);
        self.left.tab_mut().poll_changes(h, d);
        self.right.tab_mut().poll_changes(h, d);

        let mut cmds = Vec::new();
        egui::Panel::top("menu").show(ui, |ui| {
            cmds.extend(self.menu_bar(ui));
        });
        egui::Panel::top("toolbar").show(ui, |ui| {
            cmds.extend(self.toolbar(ui));
        });
        egui::Panel::bottom("fkeys").show(ui, |ui| {
            ui.add_space(2.0);
            cmds.extend(self.fkey_bar(ui));
            ui.add_space(2.0);
        });
        egui::Panel::bottom("cmdline").show(ui, |ui| {
            self.command_line(ui);
            if let Some((msg, at, err)) = &self.toast {
                if at.elapsed().as_secs() < 5 {
                    let color = if *err { egui::Color32::from_rgb(200, 60, 60) } else { ui.visuals().weak_text_color() };
                    ui.add(egui::Label::new(RichText::new(msg).color(color).small()).truncate());
                    ctx.request_repaint_after(std::time::Duration::from_secs(1));
                } else {
                    self.toast = None;
                }
            }
        });

        let cut = self.cut_paths();
        let mut left_actions = Vec::new();
        let mut right_actions = Vec::new();
        egui::CentralPanel::default().show(ui, |ui| {
            // Two panels with a divider that can be dragged (double-click: centre).
            let full = ui.available_rect_before_wrap();
            let gap = 8.0;
            let usable = (full.width() - gap).max(1.0);
            let split = if self.cfg.split.is_finite() { self.cfg.split.clamp(0.15, 0.85) } else { 0.5 };
            let left_w = (usable * split).round();
            // Tiny windows (or on request): only the active panel, in full width.
            let single = self.cfg.single_panel || full.width() < SINGLE_PANEL_BELOW;
            let (left_rect, right_rect) = if single {
                (full, full)
            } else {
                let l = egui::Rect::from_min_size(full.min, egui::vec2(left_w, full.height()));
                (l, egui::Rect::from_min_max(egui::pos2(l.right() + gap, full.top()), full.max))
            };
            let grip = if single { egui::Rect::NOTHING } else { egui::Rect::from_min_max(left_rect.right_top(), right_rect.left_bottom()) };
            let r = ui.interact(grip, ui.id().with("panel_divider"), egui::Sense::click_and_drag());
            if r.hovered() || r.dragged() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
            }
            if r.double_clicked() {
                self.cfg.split = 0.5;
            } else if r.dragged()
                && let Some(p) = r.interact_pointer_pos()
            {
                self.cfg.split = ((p.x - gap / 2.0 - full.left()) / usable).clamp(0.15, 0.85);
            }
            let stroke = if r.dragged() {
                ui.visuals().widgets.active.fg_stroke
            } else if r.hovered() {
                ui.visuals().widgets.hovered.fg_stroke
            } else {
                ui.visuals().widgets.noninteractive.bg_stroke
            };
            if !single {
                ui.painter().vline(grip.center().x, grip.y_range(), stroke);
            }
            let view = panel::View { ext_column: self.cfg.ext_column, thumbs: self.cfg.thumbnails.then_some(&self.thumbs) };
            let mut cols: Vec<egui::Ui> = [left_rect, right_rect]
                .into_iter()
                .map(|rect| {
                    let mut col = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::top_down(egui::Align::Min)));
                    col.set_clip_rect(rect.intersect(ui.clip_rect()));
                    col.set_width(rect.width());
                    col
                })
                .collect();
            let rects = {
                let qv_left = self.quick_view && self.right_active && !single;
                let qv_right = self.quick_view && !self.right_active && !single;
                for (i, col) in cols.iter_mut().enumerate() {
                    let is_right = i == 1;
                    if single && is_right != self.right_active {
                        continue;
                    }
                    let show_qv = if is_right { qv_right } else { qv_left };
                    if show_qv {
                        let src = if is_right { &self.left } else { &self.right };
                        let cur = src.tab().current().cloned();
                        let in_archive = src.tab().loc.dir().is_none();
                        let (target, info) = match &cur {
                            Some(e) if e.is_dir => (
                                None,
                                Some(format!(
                                    "📁 {}\n{}",
                                    e.path.to_string_lossy(),
                                    src.tab()
                                        .dir_sizes
                                        .get(&e.name)
                                        .map(|s| lf!("Größe: {}", "Size: {}", fsutil::format_size(*s)))
                                        .unwrap_or_else(|| l!("Leertaste/F3 berechnet die Größe", "Space/F3 calculates the size").into())
                                )),
                            ),
                            Some(_) if in_archive => (None, Some(l!("Vorschau in Archiven nicht verfügbar", "Preview not available inside archives").into())),
                            Some(e) => (Some(e.path.clone()), None),
                            None => (None, None),
                        };
                        self.qv.show(col, target.as_deref(), info);
                    } else if is_right {
                        right_actions = panel::show_panel(col, &mut self.right, "right", self.right_active, d, self.cfg.drive_bar, &cut, &view);
                    } else {
                        left_actions = panel::show_panel(col, &mut self.left, "left", !self.right_active, d, self.cfg.drive_bar, &cut, &view);
                    }
                }
                let rect = |i: usize| if single && (i == 1) != self.right_active { egui::Rect::NOTHING } else { cols[i].min_rect() };
                [rect(0), rect(1)]
            };
            ui.advance_cursor_after_rect(full);
            self.panel_rects = rects;
        });
        self.handle_panel_actions(left_actions, false, &ctx);
        self.handle_panel_actions(right_actions, true, &ctx);

        for c in cmds {
            self.run(c, &ctx);
        }

        for v in &mut self.viewers {
            v.show(&ctx);
        }
        self.log_window(&ctx);
        self.viewers.retain(|v| v.open);
        for c in &mut self.compares {
            c.show(&ctx, &self.cfg.editor);
        }
        if let Some(crate::sync::SyncRequest::Run(ops)) = self.sync.show(&ctx, self.job.is_some()) {
            let kind = JobKind::Sync { ops, to_trash: self.cfg.delete_to_trash };
            self.start_job(kind, Vec::new(), PathBuf::new(), &ctx);
        }
        self.compares.retain(|c| c.open);

        match self.search.show(&ctx) {
            Some(SearchAction::GoTo(p)) => self.goto_file(&p),
            Some(SearchAction::View(p)) => self.open_viewer(&p),
            None => {}
        }
        if self.rename.show(&ctx) {
            self.reload_all();
        }

        // While dragging files: what is dragged and what a drop will do.
        if let Some(p) = egui::DragAndDrop::payload::<panel::DragFiles>(&ctx)
            && let Some(pos) = ctx.pointer_latest_pos()
        {
            let shift = ctx.input(|i| i.modifiers.shift);
            let text = if shift {
                lf!("📄 {} Element(e) verschieben", "📄 Move {} item(s)", p.count)
            } else {
                lf!("📄 {} Element(e) kopieren  (Shift = verschieben)", "📄 Copy {} item(s)  (Shift = move)", p.count)
            };
            egui::Area::new(egui::Id::new("drag_label"))
                .order(egui::Order::Tooltip)
                .fixed_pos(pos + egui::vec2(16.0, 12.0))
                .interactable(false)
                .show(&ctx, |ui| {
                    egui::Frame::popup(ui.style()).show(ui, |ui| ui.label(text));
                });
        }

        self.job_window(&ctx);
        self.show_dialog(&ctx);

        if self.job.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        } else {
            // Keep polling for directory changes.
            ctx.request_repaint_after(std::time::Duration::from_millis(1500));
        }
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        self.cfg.left_tabs = self.left.tab_paths();
        self.cfg.right_tabs = self.right.tab_paths();
        self.cfg.left_active = self.left.active;
        self.cfg.right_active = self.right.active;
        self.cfg.left_sort = Some((self.left.tab().sort, self.left.tab().desc));
        self.cfg.right_sort = Some((self.right.tab().sort, self.right.tab().desc));
        eframe::set_value(storage, STORAGE_KEY, &self.cfg);
    }
}
