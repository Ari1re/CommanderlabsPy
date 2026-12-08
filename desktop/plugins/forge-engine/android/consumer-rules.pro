# Forge and the bridge are loaded by name and use reflection (serialization, Gson).
-keep class forge.** { *; }
-keep class commanderlab.** { *; }
-dontwarn **
