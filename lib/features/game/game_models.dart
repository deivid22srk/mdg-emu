import '../../core/bridge/pigeon_api.dart';

/// Estado da sessão de jogo (espelho de SessionDto).
class SessionData {
  const SessionData({
    required this.state,
    required this.requestedCpu,
    required this.effectiveCpu,
    required this.width,
    required this.height,
    required this.fpsLimit,
    required this.jitSupported,
    this.errorKind,
    this.detail,
  });

  const SessionData.initial()
      : state = 'idle',
        requestedCpu = 1,
        effectiveCpu = 0,
        width = 0,
        height = 0,
        fpsLimit = 0,
        jitSupported = false,
        errorKind = null,
        detail = null;

  final String state;
  final int requestedCpu;
  final int effectiveCpu;
  final int width;
  final int height;
  final int fpsLimit;
  final bool jitSupported;
  final String? errorKind;
  final String? detail;

  factory SessionData.fromDto(SessionDto dto) => SessionData(
        state: dto.state,
        requestedCpu: dto.requestedCpu,
        effectiveCpu: dto.effectiveCpu,
        width: dto.width,
        height: dto.height,
        fpsLimit: dto.fpsLimit,
        jitSupported: dto.jitSupported,
        errorKind: dto.errorKind,
        detail: dto.detail,
      );

  bool get isLive => state == 'running' || state == 'paused';
}

/// Estatísticas da sessão.
class StatsData {
  const StatsData({
    required this.fps,
    required this.instructions,
    required this.frames,
    required this.jit,
  });

  final int fps;
  final int instructions;
  final int frames;
  final bool jit;
}

/// Um gamepad físico conectado.
class GamepadDevice {
  const GamepadDevice({required this.id, required this.name});

  final int id;
  final String name;

  factory GamepadDevice.fromDto(DeviceDto dto) =>
      GamepadDevice(id: dto.id, name: dto.name);
}
