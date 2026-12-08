package com.commanderlab.forgeengine

import android.app.Activity
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.Plugin

@InvokeArg
class StartArgs {
    lateinit var assets: String
    var port: Int = 0
}

/** Runs the Forge bridge (commanderlab.bridge.Bridge.run) on its own thread, serving one game on a local port. */
@TauriPlugin
class ForgeEnginePlugin(private val activity: Activity) : Plugin(activity) {
    @Command
    fun start(invoke: Invoke) {
        try {
            val args = invoke.parseArgs(StartArgs::class.java)
            // Loaded by name: a build without the engine's jars still compiles.
            val bridge = try {
                Class.forName("commanderlab.bridge.Bridge")
            } catch (e: ClassNotFoundException) {
                invoke.reject("This build of Commander Lab doesn't include the game engine.")
                return
            }
            val run = bridge.getMethod("run", String::class.java, Int::class.javaPrimitiveType, Boolean::class.javaPrimitiveType)
            // Forge's AI searches deeply: give the game a large stack.
            val thread = Thread(null, {
                try {
                    run.invoke(null, args.assets, args.port, true)
                } catch (t: Throwable) {
                    android.util.Log.e("ForgeEngine", "The game engine stopped", t)
                }
            }, "forge-engine", 256L * 1024 * 1024)
            thread.isDaemon = true
            thread.start()
            invoke.resolve()
        } catch (e: Exception) {
            invoke.reject(e.message ?: "Couldn't start the game engine")
        }
    }
}
