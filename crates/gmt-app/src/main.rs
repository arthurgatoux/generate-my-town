//! Generate My Town : application desktop (carte, génération, visite).
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod autopilot;
mod hud;
mod map;
mod player;
mod remote;
mod session;
mod theme;
mod world;

use bevy::prelude::*;
use bevy::winit::{UpdateMode, WinitSettings};
use bevy_egui::{EguiPlugin, EguiPrimaryContextPass};

fn main() {
    let session = session::Session::new();
    App::new()
        .add_plugins(DefaultPlugins.set(WindowPlugin {
            primary_window: Some(Window {
                title: "Generate My Town".into(),
                resolution: (1280, 800).into(),
                ..default()
            }),
            ..default()
        }))
        .add_plugins((EguiPlugin::default(), avian3d::PhysicsPlugins::default()))
        // Claude pilote l'app en arrière-plan : on continue de rendre sans le focus.
        .insert_resource(WinitSettings {
            focused_mode: UpdateMode::Continuous,
            unfocused_mode: UpdateMode::Continuous,
        })
        .insert_resource(session)
        .add_plugins((
            world::WorldPlugin,
            player::PlayerPlugin,
            remote::RemotePlugin,
            map::MapPlugin,
        ))
        .add_systems(Update, (session::poll_job, session::poll_claude))
        .add_systems(
            EguiPrimaryContextPass,
            (theme::apply, hud::ui, session::toasts).chain(),
        )
        .run();
}
