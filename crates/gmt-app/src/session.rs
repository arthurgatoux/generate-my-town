//! État de l'application et tâches de génération en arrière-plan.

use crate::autopilot::{self, Run};
use bevy::prelude::*;
use bevy_egui::{EguiContexts, egui};
use gmt_core::config::{self, Config};
use gmt_core::ipc::{Layer, Response};
use gmt_core::pipeline;
use gmt_core::project::Project;
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Map,
    Visit,
}

enum JobMsg {
    Progress(String),
    Done(Result<serde_json::Value, String>),
}

pub struct Job {
    rx: Mutex<Receiver<JobMsg>>,
    pub steps: Vec<String>,
    pub project: String,
    layers: Vec<Layer>,
    reply: Option<Sender<Response>>,
    started: Instant,
    /// Lancer Claude une fois cette génération réussie (boutons de l'app seulement).
    then_claude: bool,
}

/// Au-delà, on répond « en cours » : les clients MCP abandonnent vers 60 s.
const REPLY_WITHIN_S: u64 = 40;

#[derive(Resource)]
pub struct Session {
    pub screen: Screen,
    pub config: Config,
    pub project: Option<Project>,
    pub job: Option<Job>,
    pub text_scale: f32,
    pub show_mcp: bool,
    /// Heure du jour (0-24).
    pub time: f32,
    pub time_flows: bool,
    toast: Option<(String, Instant)>,
    /// Modéliser les monuments avec Claude après chaque génération.
    pub auto_claude: bool,
    pub claude: Option<Run>,
    /// Issue de la dernière génération, pour get_project_state.
    pub last_job: Option<String>,
}

/// Demande de rechargement de couches dans la scène 3D.
#[derive(Message)]
pub struct Reload(pub Vec<Layer>);

impl Session {
    pub fn new() -> Session {
        let (config, error) = match Config::load() {
            Ok(c) => (c, None),
            Err(e) => (Config::default(), Some(e.to_string())),
        };
        let mut s = Session {
            screen: Screen::Map,
            config,
            project: None,
            job: None,
            text_scale: 1.0,
            show_mcp: false,
            time: 10.5,
            time_flows: false,
            toast: None,
            auto_claude: autopilot::enabled(),
            claude: None,
            last_job: None,
        };
        if let Some(e) = error {
            s.notify(e);
        }
        s
    }

    pub fn notify(&mut self, msg: impl Into<String>) {
        let msg = msg.into();
        info!("{msg}");
        self.toast = Some((msg, Instant::now()));
    }

    /// Ouvre un projet et recharge toute la scène.
    pub fn open(&mut self, project: Project, reload: &mut MessageWriter<Reload>) {
        // Claude travaille sur un projet précis : en changer l'arrête.
        if self
            .claude
            .as_ref()
            .is_some_and(|c| c.project != project.dir)
        {
            self.claude = None;
        }
        self.project = Some(project);
        reload.write(Reload(pipeline::LAYERS.to_vec()));
    }

    pub fn delete(&mut self, project: &Project, reload: &mut MessageWriter<Reload>) {
        if self.job.is_some() {
            return self.notify("Génération en cours : réessayer quand elle est finie");
        }
        // Sinon il réécrirait dans le dossier effacé.
        if self
            .claude
            .as_ref()
            .is_some_and(|c| c.project == project.dir)
        {
            self.claude = None;
        }
        if let Err(e) = project.delete() {
            return self.notify(format!("{e:#}"));
        }
        if self.project.as_ref().is_some_and(|p| p.dir == project.dir) {
            self.project = None;
            reload.write(Reload(pipeline::LAYERS.to_vec()));
        }
        self.notify(format!("Projet « {} » supprimé", project.meta.name));
    }

    pub fn create_project(
        &mut self,
        name: &str,
        bbox: gmt_core::geo::BBox,
        reload: &mut MessageWriter<Reload>,
    ) -> anyhow::Result<()> {
        bbox.validate(self.config.max_area_km2)?;
        let project = Project::create(&config::home(), name, bbox)?;
        self.open(project, reload);
        Ok(())
    }

    /// Lance la génération dans un thread. `reply` reçoit le résultat (appel MCP).
    pub fn generate(&mut self, layers: Vec<Layer>, refresh: bool, reply: Option<Sender<Response>>) {
        self.run_job(layers, refresh, reply, None);
    }

    /// Génération complète demandée depuis l'app : Claude prend la suite si la case est cochée.
    pub fn generate_from_ui(&mut self) {
        self.claude = None;
        self.generate(vec![Layer::All], false, None);
        let auto = self.auto_claude;
        if let Some(job) = &mut self.job {
            job.then_claude = auto;
        }
    }

    pub fn set_auto_claude(&mut self, on: bool) {
        self.auto_claude = on;
        if !on {
            self.claude = None;
        }
        if let Err(e) = autopilot::set_enabled(on) {
            self.notify(format!("réglage non enregistré : {e}"));
        }
    }

    fn start_claude(&mut self) {
        let Some(project) = self.project.clone() else {
            return;
        };
        let Some(claude) = autopilot::find(&self.config) else {
            return self.notify("Claude Code introuvable : monuments non modélisés");
        };
        match Run::start(claude, &project) {
            Ok(run) => self.claude = Some(run),
            Err(e) => self.notify(format!("Claude non lancé : {e}")),
        }
    }

    /// Modèles détaillés exportés par Blender, puis mobilier régénéré.
    pub fn blender_assets(&mut self, exe: std::path::PathBuf) {
        let step = move || {
            let dir = config::home().join("assets");
            let timeout = std::time::Duration::from_secs(300);
            gmt_core::blender::run(&exe, gmt_core::blender::PROPS_SCRIPT, &dir, timeout).map(|_| ())
        };
        self.run_job(vec![Layer::Furniture], false, None, Some(Box::new(step)));
    }

    fn run_job(
        &mut self,
        layers: Vec<Layer>,
        refresh: bool,
        reply: Option<Sender<Response>>,
        before: Option<Box<dyn FnOnce() -> anyhow::Result<()> + Send>>,
    ) {
        let fail = |reply: Option<Sender<Response>>, msg: &str| {
            if let Some(r) = reply {
                let _ = r.send(Response::error(msg));
            }
        };
        if self.job.is_some() {
            return fail(reply, "génération déjà en cours, réessayer dans un instant");
        }
        let Some(project) = self.project.clone() else {
            return fail(reply, "aucun projet ouvert : appeler select_area d'abord");
        };
        // La config peut avoir changé (clé ajoutée pendant que l'app tourne).
        if let Ok(c) = Config::load() {
            self.config = c;
        }
        let config = self.config.clone();
        let (tx, rx) = channel();
        let todo = layers.clone();
        let name = project.meta.name.clone();
        std::thread::spawn(move || {
            let progress = |m: &str| {
                let _ = tx.send(JobMsg::Progress(m.to_owned()));
            };
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                if let Some(step) = before {
                    progress("Blender : génération des assets…");
                    step()?;
                }
                let mut all = serde_json::Map::new();
                for l in todo {
                    for (k, v) in pipeline::generate(&project, &config, l, refresh, &progress)? {
                        all.insert(k, v);
                    }
                }
                anyhow::Ok(serde_json::Value::Object(all))
            }))
            .unwrap_or_else(|_| Err(anyhow::anyhow!("erreur interne pendant la génération")));
            let _ = tx.send(JobMsg::Done(result.map_err(|e| e.to_string())));
        });
        self.job = Some(Job {
            rx: Mutex::new(rx),
            steps: vec!["Démarrage…".into()],
            project: name,
            layers,
            reply,
            started: Instant::now(),
            then_claude: false,
        });
    }
}

pub fn poll_job(mut session: ResMut<Session>, mut reload: MessageWriter<Reload>) {
    let Some(mut job) = session.job.take() else {
        return;
    };
    let messages: Vec<JobMsg> = job
        .rx
        .lock()
        .map(|rx| rx.try_iter().collect())
        .unwrap_or_default();
    for m in messages {
        match m {
            JobMsg::Progress(p) => {
                info!("{p}");
                job.steps.push(p);
            }
            JobMsg::Done(result) => {
                let current = session
                    .project
                    .as_ref()
                    .is_some_and(|p| p.meta.name == job.project);
                let response = match result {
                    Ok(stats) => {
                        if current {
                            let layers = if job.layers.contains(&Layer::All) {
                                pipeline::LAYERS.to_vec()
                            } else {
                                job.layers.clone()
                            };
                            reload.write(Reload(layers));
                        }
                        session.last_job = Some("terminée".into());
                        session.notify("Génération terminée");
                        Response::data(stats)
                    }
                    Err(e) => {
                        session.last_job = Some(format!("échec : {e}"));
                        session.notify(format!("Échec de la génération : {e}"));
                        Response::error(e)
                    }
                };
                if job.then_claude && current && response.error.is_none() {
                    session.start_claude();
                }
                if let Some(r) = job.reply.take() {
                    let _ = r.send(response);
                }
                return;
            }
        }
    }
    if job.started.elapsed().as_secs() >= REPLY_WITHIN_S
        && let Some(r) = job.reply.take()
    {
        let _ = r.send(Response::data(serde_json::json!({
            "status": "en cours",
            "next": "rappeler get_project_state jusqu'à busy=null, puis lire last_generation"
        })));
    }
    session.job = Some(job);
}

pub fn poll_claude(mut session: ResMut<Session>, exit: MessageReader<AppExit>) {
    if !exit.is_empty() {
        session.claude = None;
        return;
    }
    if let Some(message) = session.claude.as_mut().and_then(Run::poll) {
        session.claude = None;
        session.notify(message);
    }
}

/// Progression et messages, visibles sur tous les écrans.
pub fn toasts(mut contexts: EguiContexts, mut session: ResMut<Session>) -> Result {
    let ctx = contexts.ctx_mut()?;
    let mut stop = false;
    if let Some(run) = &session.claude {
        egui::Window::new("Claude modélise les monuments")
            .anchor(egui::Align2::CENTER_BOTTOM, [0.0, -16.0])
            .resizable(false)
            .collapsible(false)
            .show(ctx, |ui| {
                ui.set_width(280.0);
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(run.steps.last().map_or("", String::as_str));
                });
                stop = ui.button("Arrêter").clicked();
            });
    }
    if stop {
        session.claude = None;
    }
    if let Some(job) = &session.job {
        egui::Window::new("Génération en cours")
            .anchor(egui::Align2::RIGHT_BOTTOM, [-16.0, -16.0])
            .resizable(false)
            .collapsible(false)
            .show(ctx, |ui| {
                ui.set_width(300.0);
                let start = job.steps.len().saturating_sub(5);
                for (i, step) in job.steps.iter().enumerate().skip(start) {
                    if i + 1 == job.steps.len() {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(step);
                        });
                    } else {
                        ui.weak(format!("✔ {step}"));
                    }
                }
            });
    } else if let Some((msg, since)) = &session.toast {
        if since.elapsed().as_secs() < 8 {
            egui::Area::new("toast".into())
                .anchor(egui::Align2::RIGHT_BOTTOM, [-16.0, -16.0])
                .show(ctx, |ui| {
                    egui::Frame::window(ui.style()).show(ui, |ui| {
                        ui.set_max_width(360.0);
                        ui.label(msg);
                    });
                });
        } else {
            session.toast = None;
        }
    }
    Ok(())
}
