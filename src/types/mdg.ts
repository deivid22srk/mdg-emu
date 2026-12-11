/**
 * Tipos do domínio MDG Emu, espelhando os data classes Kotlin que a ponte
 * nativa serializa. Qualquer mudança no lado Kotlin (com.mdgemu.rnbridge)
 * deve ser refletida aqui — a ponte é tipada dos dois lados.
 */

// ---------------------------------------------------------------------------
// Settings (data/Settings.kt)
// ---------------------------------------------------------------------------

export type ThemeMode = 'system' | 'light' | 'dark' | 'amoled';

export type CpuMode = 'interpreter' | 'jit';

export type ResolutionId = 'native' | '720p' | '540p' | '480p';

export type ControlMode = 'gamepad' | 'keyboard' | 'keyboard_as_gamepad';

export type StickKeyMapId = 'off' | 'wasd' | 'arrows';

export interface StickKeyMap {
  readonly id: StickKeyMapId;
  readonly up: number;
  readonly left: number;
  readonly down: number;
  readonly right: number;
}

/** Um botão posicionável do overlay (teclado virtual ou extra do gamepad). */
export interface ControlButton {
  /** Identificador estável do botão (do layout Kotlin). */
  readonly id: string;
  readonly kind: 'gamepad' | 'key';
  /** Control do EmuInput (gamepad) ou scan-code DirectInput (tecla). */
  readonly code: number;
  readonly label: string;
  /** Centro em fração da tela (0..1). */
  readonly x: number;
  readonly y: number;
  /** Multiplicador de largura (teclas largas usam 2–3). */
  readonly size: number;
}

export interface KeyboardLayout {
  readonly buttons: readonly ControlButton[];
}

/** Forma real de GamepadLayout (Kotlin): extras + clusters escondidos + offsets. */
export interface GamepadLayout {
  readonly extras: readonly ControlButton[];
  readonly hiddenClusters: readonly string[];
  readonly offsets: Readonly<Record<string, {x: number; y: number}>>;
}

/** Override por jogo; campos null herdam o global. */
export interface GameOverrides {
  readonly cpuMode: CpuMode | null;
  readonly fpsLimit: number | null;
  readonly resolution: ResolutionId | null;
  readonly touchScale: number | null;
  readonly cmdlineArgs: string | null;
  readonly controlMode: ControlMode | null;
  readonly leftStickKeys: StickKeyMapId | null;
  readonly keyboardLayout: KeyboardLayout | null;
  readonly gamepadLayout: GamepadLayout | null;
}

export interface AppSettings {
  readonly loaded: boolean;
  readonly onboardingDone: boolean;
  readonly themeMode: ThemeMode;
  readonly dynamicColor: boolean;
  readonly languageTag: string | null;
  readonly cpuMode: CpuMode;
  readonly fpsLimit: number;
  readonly resolution: ResolutionId;
  readonly showFps: boolean;
  readonly touchControlsEnabled: boolean;
  readonly touchOpacity: number;
  readonly touchScale: number;
  readonly leftHanded: boolean;
  readonly haptics: boolean;
  readonly analogSticksEnabled: boolean;
  readonly gamepadEnabled: boolean;
  readonly gameFolderUri: string | null;
  readonly lastExe: string | null;
  readonly customDriverPath: string | null;
  readonly customDriverName: string | null;
  readonly favorites: readonly string[];
  readonly recentGames: readonly string[];
  readonly recentFolders: readonly string[];
  readonly controlMode: ControlMode;
  readonly leftStickKeys: StickKeyMapId;
  readonly keyboardLayout: KeyboardLayout | null;
  readonly gamepadLayout: GamepadLayout | null;
  readonly gameOverrides: Readonly<Record<string, GameOverrides>>;
  readonly exeOverrides: Readonly<Record<string, string>>;
}

// ---------------------------------------------------------------------------
// Biblioteca (GameEntry / GameLibraryRepository / InstallModels)
// ---------------------------------------------------------------------------

export interface GameEntry {
  readonly name: string;
  readonly relativeExe: string;
  readonly groupKey: string;
  readonly key: string;
  /** Caminho file:// da capa no cache (null = usar iniciais). */
  readonly coverImage: string | null;
  /** Caminho file:// do ícone no cache (null = usar iniciais). */
  readonly iconImage: string | null;
  readonly folderLabel: string;
  readonly executables: readonly string[];
  readonly allExecutables: readonly string[];
  readonly initials: string;
}

export type InstallKind = 'zip' | 'bin_cue' | 'iso';

export interface InstallableGame {
  readonly name: string;
  readonly relativePath: string;
  readonly kind: InstallKind;
  readonly sizeBytes: number;
}

export type LibraryError =
  | 'NO_FOLDER'
  | 'PERMISSION_LOST'
  | 'READ_FAILED'
  | 'NATIVE_MISSING';

export type LibraryState =
  | {kind: 'idle'}
  | {kind: 'loading'}
  | {kind: 'empty'; folderLabel: string | null}
  | {
      kind: 'error';
      reason: LibraryError;
      detail: string | null;
    }
  | {kind: 'ready'; games: readonly GameEntry[]; installables: readonly InstallableGame[]};

// ---------------------------------------------------------------------------
// Sessão do jogo (GameSession)
// ---------------------------------------------------------------------------

export type GameErrorKind = 'NATIVE_MISSING' | 'FOLDER_LOST' | 'START_FAILED';

export type GameRuntimeState =
  | {state: 'idle'}
  | {state: 'preparing'}
  | {state: 'running'}
  | {state: 'paused'}
  | {state: 'finished'}
  | {state: 'error'; errorKind: GameErrorKind; detail: string | null};

// ---------------------------------------------------------------------------
// Instalação e conversão (InstallModels)
// ---------------------------------------------------------------------------

export type InstallPhase = 'zip' | 'cd' | 'cab' | 'finishing';

export interface InstallProgress {
  readonly phase: InstallPhase;
  readonly writtenBytes: number;
  readonly totalBytes: number;
  readonly currentFile: string | null;
  readonly filesDone: number;
  readonly filesTotal: number;
}

export interface InstallEstimate {
  readonly gameBytes: number;
  readonly needsBytes: number;
  readonly freeBytes: number;
}

export type InstallState =
  | {kind: 'idle'}
  | {kind: 'estimating'; item: InstallableGame}
  | {
      kind: 'confirming';
      item: InstallableGame;
      estimate: InstallEstimate;
      keepSource: boolean;
    }
  | {kind: 'running'; item: InstallableGame; progress: InstallProgress}
  | {kind: 'done'; item: InstallableGame; dirName: string}
  | {kind: 'failed'; item: InstallableGame; message: string};

export interface ConvertProgress {
  readonly writtenBytes: number;
  readonly totalBytes: number;
}

export type ConvertState =
  | {kind: 'idle'}
  | {
      kind: 'editing';
      item: InstallableGame;
      gameName: string;
      coverUri: string | null;
      resizing: boolean;
      error: string | null;
      outputName: string;
    }
  | {kind: 'running'; item: InstallableGame; progress: ConvertProgress}
  | {kind: 'done'; item: InstallableGame; outputName: string}
  | {kind: 'failed'; item: InstallableGame; message: string};

// ---------------------------------------------------------------------------
// Snapshot completo (evento mdgState)
// ---------------------------------------------------------------------------

export interface LogLine {
  readonly tag: string;
  readonly message: string;
  readonly time: number;
}

export interface Insets {
  readonly top: number;
  readonly bottom: number;
  readonly left: number;
  readonly right: number;
}

export interface DeviceInfo {
  readonly locale: string;
  readonly nativeAvailable: boolean;
  readonly appVersion: string;
  readonly accentHex: string | null;
  readonly gameHostVisible: boolean;
}

export interface MdgStateSnapshot {
  readonly seq: number;
  readonly settings: AppSettings;
  readonly library: LibraryState;
  readonly selectedGame: GameEntry | null;
  readonly session: GameRuntimeState;
  readonly install: InstallState;
  readonly convert: ConvertState;
  readonly driverInstallError: string | null;
  readonly insets: Insets;
  readonly device: DeviceInfo;
  readonly logs: readonly LogLine[];
}

// ---------------------------------------------------------------------------
// Sobre / diagnóstico
// ---------------------------------------------------------------------------

export interface NativeDiagnostics {
  readonly version: string;
  readonly gpuStatus: string;
  readonly jitStatus: string;
  readonly presentStatus: string;
  readonly lastError: string;
}

// ---------------------------------------------------------------------------
// Rotas da navegação (tipadas)
// ---------------------------------------------------------------------------

export type RootRoute =
  | {name: 'library'}
  | {name: 'details'}
  | {name: 'settings'}
  | {name: 'settingsCategory'; segment: string}
  | {name: 'gameSettings'}
  | {name: 'convert'}
  | {name: 'controls'}
  | {name: 'folders'}
  | {name: 'saves'}
  | {name: 'about'};
