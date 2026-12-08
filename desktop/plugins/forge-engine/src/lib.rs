//! Android only: runs Commander Lab's Forge bridge (forge-bridge/, built
//! against Forge's engine modules) on a thread inside the app, listening on
//! a local port. The table (core/src/table.rs) connects to that port the
//! same way it talks to the bridge process on desktop. CI puts the engine's
//! jars in android/libs; a build without them reports that it can't host.

use tauri::{
    plugin::{Builder, TauriPlugin},
    Runtime,
};

#[cfg(target_os = "android")]
use tauri::Manager;

#[cfg(target_os = "android")]
const PLUGIN_IDENTIFIER: &str = "com.commanderlab.forgeengine";

#[cfg(target_os = "android")]
struct Engine<R: Runtime>(tauri::plugin::PluginHandle<R>);

pub fn init<R: Runtime>() -> TauriPlugin<R> {
    Builder::new("forge-engine")
        .setup(|_app, _api| {
            #[cfg(target_os = "android")]
            {
                let handle = _api.register_android_plugin(PLUGIN_IDENTIFIER, "ForgeEnginePlugin")?;
                _app.manage(Engine(handle));
            }
            Ok(())
        })
        .build()
}

/// Start the engine: Forge's data in `assets` (a folder with res/), serving on 127.0.0.1:`port`.
#[cfg(target_os = "android")]
pub fn start<R: Runtime>(app: &tauri::AppHandle<R>, assets: &str, port: u16) -> Result<(), String> {
    let engine = app.try_state::<Engine<R>>().ok_or("The game engine isn't ready yet.")?;
    engine
        .0
        .run_mobile_plugin::<serde_json::Value>("start", serde_json::json!({ "assets": assets, "port": port }))
        .map(|_| ())
        .map_err(|e| e.to_string())
}

#[cfg(not(target_os = "android"))]
pub fn start<R: Runtime>(_app: &tauri::AppHandle<R>, _assets: &str, _port: u16) -> Result<(), String> {
    Err("The in-app engine is only used on Android.".into())
}
