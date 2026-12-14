import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';

/// Mocka os canais Pigeon no ambiente de teste: toda chamada Dart → host
/// devolve resposta vazia válida (métodos void), sem MissingPluginException.
/// Chama depois de `TestWidgetsFlutterBinding.ensureInitialized()`.
void installFakeBridge() {
  const channels = <String>[
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.addRecentFolder',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.cancelAxisCapture',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.cancelConvert',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.cancelInstall',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.clearCustomDriver',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.clearGameActiveProfile',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.clearLog',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.confirmConvert',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.confirmInstall',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.deleteProfile',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.dismissConvert',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.dismissInstall',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.ensureAllFilesAccess',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.exportProfile',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.getConnectedGamepads',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.getEffectiveLayouts',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.getLog',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.getNativeConfig',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.getProfiles',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.getSettings',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.hapticTick',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.hasAllFilesAccess',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.importProfile',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.pauseGame',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.pickConvertCover',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.pickDriverZip',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.pickFolder',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.prepareGame',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.refreshGamepads',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.removeConvertCover',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.requestConvert',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.requestInstall',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.resetBehavior',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.resetPhysicalMapping',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.resumeGame',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.retryConvert',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.saveProfileJson',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.scanLibrary',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.sendAxis',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.sendInjectedKey',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.sendInput',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.sendKey',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.sendMouseAbs',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.sendMouseButton',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.sendMouseMove',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.sendMouseWheel',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.setActiveGamepad',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.setActiveProfile',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.setAnalogSticksEnabled',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.setBindingCaptureActive',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.setControlMode',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.setConvertName',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.setCpuMode',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.setEditorMode',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.setExecutableOverride',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.setFpsLimit',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.setGameMode',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.setGameOverrideJson',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.setGamepadEnabled',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.setGamepadLayoutJson',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.setGamepadProbeActive',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.setGamepadUiCapture',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.setHaptics',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.setInstallKeepSource',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.setKeyboardLayoutJson',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.setLanguageTag',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.setLeftHanded',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.setLeftStickKeys',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.setOnboardingDone',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.setPhysicalButtonBinding',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.setPhysicalStickAxis',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.setResolution',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.setShowFps',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.setThemeMode',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.setTouchControlsEnabled',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.setTouchMouseAcceleration',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.setTouchMouseButtons',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.setTouchMouseMode',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.setTouchMouseSensitivity',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.setTouchOpacity',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.setTouchScale',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.startAxisCapture',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.stopGame',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.toggleFavorite',
    'dev.flutter.pigeon.mdg_emu.MdgHostApi.updateFpsLimit',
  ];
  for (final channel in channels) {
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockDecodedMessageHandler<Object?>(
          BasicMessageChannel<Object?>(channel, PigeonTestCodec()),
          (message) async => null,
        );
  }
}

/// Codec neutro: repassa o envelope sem decodificar.
class PigeonTestCodec extends MessageCodec<Object?> {
  // non-const: MessageCodec não tem construtor constante.
  PigeonTestCodec();

  @override
  Object? decodeMessage(ByteData? message) => message == null
      ? null
      : (const StandardMessageCodec().decodeMessage(message));

  @override
  ByteData? encodeMessage(Object? message) =>
      const StandardMessageCodec().encodeMessage(message);
}
