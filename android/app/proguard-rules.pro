# Regras do R8/ProGuard para o MDG Emu.
#
# O app fala com o Rust por JNI. O R8 não enxerga as chamadas nativas (feitas
# em runtime), então preservamos os pontos de entrada JNI.

# Mantém a Activity e a ponte JNI (nomes de classe/método usados pelo Rust).
-keep class com.mdgemu.MainActivity { *; }
-keep class com.mdgemu.NativeBridge { *; }

# Qualquer classe anotada com @Keep do AndroidX.
-keep @androidx.annotation.Keep class * { *; }

# Métodos nativos: não podem ser renomeados nem removidos.
-keepclasseswithmembers class * {
    native <methods>;
}

# Evita avisos de classes opcionais não resolvidas.
-dontwarn org.jetbrains.annotations.**

# Preserva o número de linha para relatórios de crash legíveis.
-keepattributes SourceFile,LineNumberTable
-renamesourcefileattribute SourceFile
