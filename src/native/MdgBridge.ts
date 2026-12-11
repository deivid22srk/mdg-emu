/**
 * Wrapper tipado do módulo nativo `MdgBridge`.
 *
 * O módulo clássico (com.mdgemu.rnbridge.MdgBridgeModule) é acessado pela
 * camada de interop da New Architecture. Todos os comandos espelham métodos
 * do `AppViewModel` Kotlin; o estado chega como snapshots serializados no
 * evento `mdgState`.
 */
import {NativeEventEmitter, NativeModules, Platform} from 'react-native';
import type {
  ControlButton,
  ControlMode,
  CpuMode,
  GameEntry,
  GamepadLayout,
  KeyboardLayout,
  MdgStateSnapshot,
  NativeDiagnostics,
  ResolutionId,
  StickKeyMapId,
  ThemeMode,
} from '../types/mdg';

/** Forma crua exportada pelo módulo nativo (todos os métodos são promises). */
interface RawMdgBridgeModule {
  getState(): Promise<MdgStateSnapshot>;
  getStrings(): Promise<Record<string, string>>;
  getDiagnostics(): Promise<NativeDiagnostics>;
  getSaveEntries(): Promise<string[]>;

  pickFolder(initialUri: string | null): Promise<string | null>;
  pickCoverImage(): Promise<string | null>;
  pickDriverZip(): Promise<string | null>;

  selectGame(gameKey: string): Promise<void>;
  setGameExecutable(gameKey: string, relativeExe: string): Promise<void>;
  refreshLibrary(): Promise<void>;
  onFolderChosen(uri: string): Promise<void>;
  grantAllFilesAccess(): Promise<void>;
  hasAllFilesAccess(): Promise<boolean>;

  setOnboardingDone(done: boolean): Promise<void>;
  setThemeMode(mode: ThemeMode): Promise<void>;
  setDynamicColor(enabled: boolean): Promise<void>;
  setLanguageTag(tag: string | null): Promise<void>;
  setCpuMode(mode: CpuMode): Promise<void>;
  setFpsLimit(fps: number): Promise<void>;
  setResolution(resolution: ResolutionId): Promise<void>;
  setShowFps(enabled: boolean): Promise<void>;
  setTouchControlsEnabled(enabled: boolean): Promise<void>;
  setTouchOpacity(value: number): Promise<void>;
  setTouchScale(value: number): Promise<void>;
  setLeftHanded(enabled: boolean): Promise<void>;
  setHaptics(enabled: boolean): Promise<void>;
  setAnalogSticksEnabled(enabled: boolean): Promise<void>;
  setControlMode(mode: ControlMode): Promise<void>;
  setLeftStickKeys(map: StickKeyMapId): Promise<void>;
  setKeyboardLayout(layout: KeyboardLayout | null): Promise<void>;
  setGamepadLayout(layout: GamepadLayout | null): Promise<void>;
  resetBehaviorToDefaults(): Promise<void>;

  setGameControlMode(gameKey: string, mode: ControlMode | null): Promise<void>;
  setGameLeftStickKeys(gameKey: string, map: StickKeyMapId | null): Promise<void>;
  setGameKeyboardLayout(gameKey: string, layout: KeyboardLayout | null): Promise<void>;
  setGameGamepadLayout(gameKey: string, layout: GamepadLayout | null): Promise<void>;
  setGameOverride(gameKey: string, jsonValues: string): Promise<void>;
  clearGameOverride(gameKey: string): Promise<void>;

  toggleFavorite(gameKey: string): Promise<void>;
  folderDisplayName(uri: string): Promise<string>;

  requestInstall(itemKey: string): Promise<void>;
  setInstallKeepSource(keep: boolean): Promise<void>;
  confirmInstall(): Promise<void>;
  cancelInstall(): Promise<void>;
  dismissInstallState(): Promise<void>;

  requestConvert(itemKey: string): Promise<void>;
  setConvertName(name: string): Promise<void>;
  setConvertCover(uri: string | null): Promise<void>;
  confirmConvert(): Promise<void>;
  cancelConvert(): Promise<void>;
  dismissConvertState(): Promise<void>;

  installTurnipDriver(uri: string): Promise<void>;
  clearCustomDriver(): Promise<void>;

  startGame(gameKey: string): Promise<boolean>;
  exitGame(): Promise<void>;
  pauseGame(): Promise<void>;
  resumeGame(): Promise<void>;
}

const raw = NativeModules.MdgBridge as RawMdgBridgeModule | undefined;

function bridge(): RawMdgBridgeModule {
  if (raw == null) {
    throw new Error(
      'MdgBridge nativo indisponível: o build não contém o módulo (veja com.mdgemu.rnbridge).',
    );
  }
  return raw;
}

export function isBridgeAvailable(): boolean {
  return raw != null;
}

/** Eventos fora do snapshot de estado (de baixa frequência e alto valor). */
export type MdgEvent =
  | {type: 'gameExited'}
  | {type: 'folderPicked'; uri: string | null}
  | {type: 'coverPicked'; uri: string | null}
  | {type: 'driverPicked'; uri: string | null};

type Listener = (event: MdgEvent) => void;

const emitter =
  Platform.OS === 'android' && raw != null
    ? new NativeEventEmitter<{
        mdgEvent: [MdgEvent];
        mdgState: [MdgStateSnapshot];
      }>(NativeModules.MdgBridge)
    : null;

/** Assina os eventos pontuais da ponte nativa. Devolve a função de cancelamento. */
export function addMdgEventListener(listener: Listener): () => void {
  if (emitter == null) {
    return () => undefined;
  }
  const subscription = emitter.addListener('mdgEvent', listener);
  return () => subscription.remove();
}

/** API tipada usada pela UI. Cada comando corresponde a um método do ViewModel. */
export const MdgBridge = {
  getState: (): Promise<MdgStateSnapshot> => bridge().getState(),
  getStrings: (): Promise<Record<string, string>> => bridge().getStrings(),
  getDiagnostics: (): Promise<NativeDiagnostics> => bridge().getDiagnostics(),
  getSaveEntries: (): Promise<string[]> => bridge().getSaveEntries(),

  pickFolder: (initialUri: string | null): Promise<string | null> =>
    bridge().pickFolder(initialUri),
  pickCoverImage: (): Promise<string | null> => bridge().pickCoverImage(),
  pickDriverZip: (): Promise<string | null> => bridge().pickDriverZip(),

  selectGame: (gameKey: string): Promise<void> => bridge().selectGame(gameKey),
  setGameExecutable: (gameKey: string, relativeExe: string): Promise<void> =>
    bridge().setGameExecutable(gameKey, relativeExe),
  refreshLibrary: (): Promise<void> => bridge().refreshLibrary(),
  onFolderChosen: (uri: string): Promise<void> => bridge().onFolderChosen(uri),
  grantAllFilesAccess: (): Promise<void> => bridge().grantAllFilesAccess(),
  hasAllFilesAccess: (): Promise<boolean> => bridge().hasAllFilesAccess(),

  setOnboardingDone: (done: boolean): Promise<void> =>
    bridge().setOnboardingDone(done),
  setThemeMode: (mode: ThemeMode): Promise<void> => bridge().setThemeMode(mode),
  setDynamicColor: (enabled: boolean): Promise<void> =>
    bridge().setDynamicColor(enabled),
  setLanguageTag: (tag: string | null): Promise<void> =>
    bridge().setLanguageTag(tag),
  setCpuMode: (mode: CpuMode): Promise<void> => bridge().setCpuMode(mode),
  setFpsLimit: (fps: number): Promise<void> => bridge().setFpsLimit(fps),
  setResolution: (resolution: ResolutionId): Promise<void> =>
    bridge().setResolution(resolution),
  setShowFps: (enabled: boolean): Promise<void> =>
    bridge().setShowFps(enabled),
  setTouchControlsEnabled: (enabled: boolean): Promise<void> =>
    bridge().setTouchControlsEnabled(enabled),
  setTouchOpacity: (value: number): Promise<void> =>
    bridge().setTouchOpacity(value),
  setTouchScale: (value: number): Promise<void> =>
    bridge().setTouchScale(value),
  setLeftHanded: (enabled: boolean): Promise<void> =>
    bridge().setLeftHanded(enabled),
  setHaptics: (enabled: boolean): Promise<void> => bridge().setHaptics(enabled),
  setAnalogSticksEnabled: (enabled: boolean): Promise<void> =>
    bridge().setAnalogSticksEnabled(enabled),
  setControlMode: (mode: ControlMode): Promise<void> =>
    bridge().setControlMode(mode),
  setLeftStickKeys: (map: StickKeyMapId): Promise<void> =>
    bridge().setLeftStickKeys(map),
  setKeyboardLayout: (layout: KeyboardLayout | null): Promise<void> =>
    bridge().setKeyboardLayout(layout),
  setGamepadLayout: (layout: GamepadLayout | null): Promise<void> =>
    bridge().setGamepadLayout(layout),
  resetBehaviorToDefaults: (): Promise<void> =>
    bridge().resetBehaviorToDefaults(),

  setGameControlMode: (gameKey: string, mode: ControlMode | null): Promise<void> =>
    bridge().setGameControlMode(gameKey, mode),
  setGameLeftStickKeys: (gameKey: string, map: StickKeyMapId | null): Promise<void> =>
    bridge().setGameLeftStickKeys(gameKey, map),
  setGameKeyboardLayout: (gameKey: string, layout: KeyboardLayout | null): Promise<void> =>
    bridge().setGameKeyboardLayout(gameKey, layout),
  setGameGamepadLayout: (gameKey: string, layout: GamepadLayout | null): Promise<void> =>
    bridge().setGameGamepadLayout(gameKey, layout),
  /** Recebe os overrides como JSON (o mapa é variável demais para named args). */
  setGameOverride: (gameKey: string, values: GameOverridePatch): Promise<void> =>
    bridge().setGameOverride(gameKey, JSON.stringify(values)),
  clearGameOverride: (gameKey: string): Promise<void> =>
    bridge().clearGameOverride(gameKey),

  toggleFavorite: (gameKey: string): Promise<void> =>
    bridge().toggleFavorite(gameKey),
  folderDisplayName: (uri: string): Promise<string> => bridge().folderDisplayName(uri),

  requestInstall: (itemKey: string): Promise<void> =>
    bridge().requestInstall(itemKey),
  setInstallKeepSource: (keep: boolean): Promise<void> =>
    bridge().setInstallKeepSource(keep),
  confirmInstall: (): Promise<void> => bridge().confirmInstall(),
  cancelInstall: (): Promise<void> => bridge().cancelInstall(),
  dismissInstallState: (): Promise<void> => bridge().dismissInstallState(),

  requestConvert: (itemKey: string): Promise<void> =>
    bridge().requestConvert(itemKey),
  setConvertName: (name: string): Promise<void> =>
    bridge().setConvertName(name),
  setConvertCover: (uri: string | null): Promise<void> =>
    bridge().setConvertCover(uri),
  confirmConvert: (): Promise<void> => bridge().confirmConvert(),
  cancelConvert: (): Promise<void> => bridge().cancelConvert(),
  dismissConvertState: (): Promise<void> => bridge().dismissConvertState(),

  installTurnipDriver: (uri: string): Promise<void> =>
    bridge().installTurnipDriver(uri),
  clearCustomDriver: (): Promise<void> => bridge().clearCustomDriver(),

  startGame: (gameKey: string): Promise<boolean> => bridge().startGame(gameKey),
  exitGame: (): Promise<void> => bridge().exitGame(),
  pauseGame: (): Promise<void> => bridge().pauseGame(),
  resumeGame: (): Promise<void> => bridge().resumeGame(),
};

/** Campos do override por jogo que a UI pode alterar (JSON seguro). */
export type GameOverridePatch = {
  cpuMode?: CpuMode | null;
  fpsLimit?: number | null;
  resolution?: ResolutionId | null;
  touchScale?: number | null;
  cmdlineArgs?: string | null;
  controlMode?: ControlMode | null;
  leftStickKeys?: StickKeyMapId | null;
  keyboardLayout?: ControlButton[] | null;
  gamepadLayout?: GamepadLayout | null;
};

/** Nome do evento de snapshot emitido pela ponte (consumido pelo store). */
export const MDG_STATE_EVENT = 'mdgState' as const;

/** Assina os snapshots de estado. Devolve a função de cancelamento. */
export function addMdgStateListener(
  listener: (snapshot: MdgStateSnapshot) => void,
): () => void {
  if (emitter == null) {
    return () => undefined;
  }
  const subscription = emitter.addListener('mdgState', event => {
    listener(event);
  });
  return () => subscription.remove();
}

/** Agrupa jogos por pasta (espelha GameGrouping.kt: primeira pasta do caminho). */
export function groupLabelOf(game: GameEntry): string {
  const first = game.relativeExe.split('/')[0];
  return first === undefined || first.length === 0 ? game.name : first;
}
