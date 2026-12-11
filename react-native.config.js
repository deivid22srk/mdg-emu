/**
 * Configuração do CLI do React Native para este repositório.
 *
 * O projeto Android vive em `android/` (Kotlin DSL, build.gradle.kts) e o
 * pacote npm fica na raiz (ao lado do workspace Cargo). Fixar `sourceDir`
 * garante que `react-native config` / autolinking encontrem o app mesmo
 * com outros diretórios de projeto (site/, crates/) na raiz.
 */
module.exports = {
  project: {
    android: {
      sourceDir: 'android',
    },
  },
};
