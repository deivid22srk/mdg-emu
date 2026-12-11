# Regras do R8/ProGuard para o MDG Emu.
#
# O app fala com o Rust por JNI e a UI é React Native (módulos nativos clássicos
# registrados por reflexão no tempo de execução). Preservamos os pontos de
# entrada JNI e a superfície dos módulos nativos do RN.

# Mantém a Activity e a ponte JNI (nomes de classe/método usados pelo Rust).
-keep class com.mdgemu.MainActivity { *; }
-keep class com.mdgemu.NativeBridge { *; }

# Ponte RN: nomes dos módulos/métodos @ReactMethod são acessados por JS.
-keep class com.mdgemu.rnbridge.** { *; }

# Qualquer classe anotada com @Keep do AndroidX.
-keep @androidx.annotation.Keep class * { *; }

# Métodos nativos: não podem ser renomeados nem removidos.
-keepclasseswithmembers class * {
    native <methods>;
}

# React Native: os AARs já trazem consumer rules, mas garantimos a superfície
# usada por reflexão (Catalyst/TurboModule interop e eventos).
-keep class com.facebook.react.bridge.JavaMethodAccessor { *; }
-keep class * implements com.facebook.react.bridge.JavaScriptModule { *; }
-keep class * extends com.facebook.react.bridge.ReactContextBaseJavaModule { *; }
-keep class * extends com.facebook.react.uimanager.ViewManager { *; }
-keepclassmembers class * {
    @com.facebook.react.bridge.ReactMethod <methods>;
}
-keep,includedescriptorclasses class com.facebook.react.bridge.** { *; }

# Evita avisos de classes opcionais não resolvidas (RN + JDK 17).
-dontwarn org.jetbrains.annotations.**
-dontwarn com.facebook.react.**

# Preserva o número de linha para relatórios de crash legíveis.
-keepattributes SourceFile,LineNumberTable
-renamesourcefileattribute SourceFile
