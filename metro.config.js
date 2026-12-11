const {getDefaultConfig, mergeConfig} = require('@react-native/metro-config');

/**
 * Metro configuration
 * https://reactnative.dev/docs/metro
 *
 * O projeto raiz também contém o workspace Rust (crates/) e o site estático
 * (site/): ambos ficam fora do resolver para o Metro não inspecionar código
 * alheio ao app.
 *
 * @type {import('@react-native/metro-config').MetroConfig}
 */
const config = {
  resolver: {
    blockList: [/\/site\/.*/, /\/crates\/.*/, /\/xtask\/.*/, /\/tools\/.*/],
  },
};

module.exports = mergeConfig(getDefaultConfig(__dirname), config);
