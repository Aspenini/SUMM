# UniFFI bindings call into the native library through JNA.
-keep class com.sun.jna.** { *; }
-keep class * implements com.sun.jna.** { *; }
-keep class dev.summ.core.** { *; }
-keep class dev.summ.engine.** { *; }
-dontwarn java.awt.**
