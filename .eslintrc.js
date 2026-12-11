module.exports = {
  root: true,
  extends: '@react-native',
  rules: {
    // O app usa módulos nativos clássicos via interop: sem react-hooks
    // agressivo demais, mas mantendo as regras padrão do preset RN.
    'react-native/no-inline-styles': 'warn',
    // `void promise()` é o padrão do app para fire-and-forget em callbacks
    // (`onPress={() => void ...}`) e em statements — desligado de propósito.
    'no-void': 'off',
  },
  ignorePatterns: ['node_modules/', 'android/app/build/', 'site/', 'crates/'],
};
