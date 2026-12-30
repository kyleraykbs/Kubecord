# Made faster and smaller, not harder to read: what goes wrong is told by name.
-dontobfuscate

# The Rust side calls these by name.
-keep class io.github.kyleraykbs.kubecord.Core { *; }
-keep class * implements io.github.kyleraykbs.kubecord.Core$Listener { void onEvent(java.lang.String); }
-keep interface io.github.kyleraykbs.kubecord.CallVideo$Phone { *; }
-keep class * implements io.github.kyleraykbs.kubecord.CallVideo$Phone { *; }
-keepclasseswithmembers class * { native <methods>; }

# Tesseract's own code reaches into its classes.
-keep class com.googlecode.tesseract.android.** { *; }
-keep class com.googlecode.leptonica.android.** { *; }

# Named by a library, needed by nothing when it runs.
-dontwarn javax.annotation.Nullable
