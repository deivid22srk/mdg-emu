import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:mdg_emu/core/design/tokens.dart';
import 'package:mdg_emu/features/library/library_models.dart';
import 'package:mdg_emu/features/settings/settings_models.dart';

/// Cobertura das camadas de estado/domínio Dart: decodificação das
/// preferências, resolução efetiva (override por jogo) e modelos.
void main() {
  final settingsJson = jsonEncode({
    'onboardingDone': true,
    'themeMode': 'dark',
    'languageTag': null,
    'cpuMode': 'jit',
    'fpsLimit': 60,
    'resolution': 'native',
    'showFps': true,
    'touchControls': true,
    'touchOpacity': 0.55,
    'touchScale': 1.1,
    'leftHanded': true,
    'haptics': false,
    'analogSticks': true,
    'gamepadEnabled': true,
    'gameFolderUri': 'content://test/pasta',
    'lastExe': null,
    'customDriverPath': null,
    'customDriverName': null,
    'favorites': ['Madagascar'],
    'recentGames': ['Madagascar'],
    'recentFolders': [],
    'controlMode': 'gamepad',
    'touchMouseMode': 'trackpad',
    'touchMouseSensitivity': 1.5,
    'touchMouseAcceleration': 0,
    'touchMouseButtons': false,
    'leftStickKeys': 'wasd',
    'keyboardLayout': null,
    'gamepadLayout': null,
    'profiles': [
      {
        'id': 'default-gamepad',
        'name': 'Gamepad padrão',
        'mode': 'gamepad',
        'cursorSpeed': 1.0,
        'elements': [
          {
            'id': 'el-1',
            'type': 'button',
            'shape': 'circle',
            'x': 0.9,
            'y': 0.8,
            'scale': 1.0,
            'opacity': 1.0,
            'label': 'A',
            'toggle': false,
            'visible': true,
            'bindings': [
              {'target': 'pad', 'code': 5, 'label': 'A'},
            ],
          },
        ],
      },
    ],
    'activeByMode': {'gamepad': 'default-gamepad'},
    'activeByGame': {},
    'physicalMapping': {
      'buttons': {'5': 102},
      'sticks': {'0:0': 0, '0:1': 1},
    },
    'activeGamepadId': -1,
    'gameOverrides': {
      'Cfn Antz': {
        'cpuMode': 'interpreter',
        'fpsLimit': null,
        'resolution': '480p',
        'touchScale': null,
        'cmdlineArgs': '-C2',
        'controlMode': null,
        'leftStickKeys': null,
        'keyboardLayout': null,
        'gamepadLayout': null,
      },
    },
    'exeOverrides': {'Cfn Antz': 'Cfn Antz/antz.exe'},
  });

  group('AppSettingsState.fromJson', () {
    test('decodifica todos os campos do contrato', () {
      final settings = AppSettingsState.fromJson(settingsJson);
      expect(settings.loaded, isTrue);
      expect(settings.onboardingDone, isTrue);
      expect(settings.themeMode, ThemeModeData.dark);
      expect(settings.cpuMode, 'jit');
      expect(settings.fpsLimit, 60);
      expect(settings.touchOpacity, 0.55);
      expect(settings.leftHanded, isTrue);
      expect(settings.haptics, isFalse);
      expect(settings.gameFolderUri, 'content://test/pasta');
      expect(settings.favorites, {'Madagascar'});
      expect(settings.controlMode, 'gamepad');
      expect(settings.leftStickKeys, 'wasd');
      expect(settings.touchMouseSensitivity, 1.5);
      expect(settings.gamepadEnabled, isTrue);
      expect(settings.physicalButtons[5], 102);
      expect(settings.physicalSticks['0:0'], 0);
      expect(settings.profiles.length, 1);
      expect(settings.profiles.first.elements.first.label, 'A');
      expect(settings.exeOverrides['Cfn Antz'], 'Cfn Antz/antz.exe');
    });

    test('estado inicial: não carregado e onboarding pendente', () {
      final initial = AppSettingsState.initial();
      expect(initial.loaded, isFalse);
      expect(initial.onboardingDone, isFalse);
      expect(initial.themeMode, ThemeModeData.system);
    });
  });

  group('effectiveFor (espelho de AppSettings.effectiveFor)', () {
    test('sem override: herda o global', () {
      final settings = AppSettingsState.fromJson(settingsJson);
      final effective = settings.effectiveFor('Madagascar');
      expect(effective.cpuMode, 'jit');
      expect(effective.fpsLimit, 60);
      expect(effective.resolution, 'native');
      expect(effective.touchScale, 1.1);
      expect(effective.cmdlineArgs, '');
    });

    test('com override: campos por jogo vencem (Antz -C2)', () {
      final settings = AppSettingsState.fromJson(settingsJson);
      final effective = settings.effectiveFor('Cfn Antz');
      expect(effective.cpuMode, 'interpreter');
      expect(effective.resolution, '480p');
      expect(effective.cmdlineArgs, '-C2');
    });

    test('args padrão do Antz sem override explícito', () {
      expect(EffectiveSettings.defaultCmdlineArgs('Cfn Antz/antz.exe'), '-C2');
      expect(EffectiveSettings.defaultCmdlineArgs('Madagascar'), '');
      expect(EffectiveSettings.defaultCmdlineArgs(null), '');
    });
  });

  group('GameOverridesData', () {
    test('serializa de volta para o host', () {
      const override = GameOverridesData(
        cpuMode: 'interpreter',
        fpsLimit: null,
        resolution: '480p',
        touchScale: null,
        cmdlineArgs: '-C2',
        controlMode: null,
        leftStickKeys: null,
        keyboardLayoutJson: null,
        gamepadLayoutJson: null,
      );
      final json = jsonEncode(override.toJson());
      final roundTrip = GameOverridesData.fromJson(
        (jsonDecode(json) as Map<String, dynamic>),
      );
      expect(roundTrip.cpuMode, 'interpreter');
      expect(roundTrip.cmdlineArgs, '-C2');
      expect(roundTrip.fpsLimit, isNull);
      expect(roundTrip.isEmpty, isFalse);
    });

    test('vazio quando tudo herda', () {
      const override = GameOverridesData(
        cpuMode: null,
        fpsLimit: null,
        resolution: null,
        touchScale: null,
        cmdlineArgs: null,
        controlMode: null,
        leftStickKeys: null,
        keyboardLayoutJson: null,
        gamepadLayoutJson: null,
      );
      expect(override.isEmpty, isTrue);
    });
  });

  group('GameEntryData', () {
    test('iniciais e chave estável', () {
      const game = GameEntryData(
        name: 'Madagascar',
        relativeExe: 'Game/Game.exe',
        key: 'Game',
        folderLabel: 'Game',
        executables: ['Game/Game.exe'],
      );
      expect(game.initials, 'MA');
      expect(game.key, 'Game');
      expect(game.coverSeed, game.coverSeed); // estável
    });

    test('uma palavra usa duas letras', () {
      const game = GameEntryData(
        name: 'antz',
        relativeExe: 'antz.exe',
        key: '',
        folderLabel: '',
        executables: [],
      );
      expect(game.initials, 'AN');
    });

    test('withExecutable mantém o resto', () {
      const game = GameEntryData(
        name: 'Jogo',
        relativeExe: 'a.exe',
        key: 'k',
        folderLabel: '',
        executables: ['a.exe', 'b.exe'],
      );
      final other = game.withExecutable('b.exe');
      expect(other.relativeExe, 'b.exe');
      expect(other.name, 'Jogo');
      expect(other.key, 'k');
    });
  });

  group('LibraryData', () {
    test('status e listas', () {
      const data = LibraryData(status: 'ready');
      expect(data.status, 'ready');
      expect(data.games, isEmpty);
      expect(data.installables, isEmpty);
    });
  });
}
