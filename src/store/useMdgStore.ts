/**
 * Estado global do shell RN. O Kotlin é a fonte da verdade (AppViewModel):
 * o store guarda o último snapshot recebido e expõe seletores tipados.
 */
import {create} from 'zustand';
import type {MdgStateSnapshot} from '../types/mdg';
import {
  MdgBridge,
  addMdgEventListener,
  addMdgStateListener,
  isBridgeAvailable,
} from '../native/MdgBridge';

interface MdgStore {
  snapshot: MdgStateSnapshot | null;
  ready: boolean;
  /** Chamado uma vez no boot: pega o estado inicial e assina os eventos. */
  connect: () => () => void;
}

const emptySnapshot: MdgStateSnapshot = {
  seq: 0,
  settings: {
    loaded: false,
    onboardingDone: false,
    themeMode: 'system',
    dynamicColor: true,
    languageTag: null,
    cpuMode: 'jit',
    fpsLimit: 60,
    resolution: 'native',
    showFps: true,
    touchControlsEnabled: true,
    touchOpacity: 0.55,
    touchScale: 1,
    leftHanded: false,
    haptics: true,
    analogSticksEnabled: true,
    gamepadEnabled: true,
    gameFolderUri: null,
    lastExe: null,
    customDriverPath: null,
    customDriverName: null,
    favorites: [],
    recentGames: [],
    recentFolders: [],
    controlMode: 'gamepad',
    leftStickKeys: 'off',
    keyboardLayout: null,
    gamepadLayout: null,
    gameOverrides: {},
    exeOverrides: {},
  },
  library: {kind: 'idle'},
  selectedGame: null,
  session: {state: 'idle'},
  install: {kind: 'idle'},
  convert: {kind: 'idle'},
  driverInstallError: null,
  insets: {top: 0, bottom: 0, left: 0, right: 0},
  device: {
    locale: 'pt-BR',
    nativeAvailable: false,
    appVersion: '',
    accentHex: null,
    gameHostVisible: false,
  },
  logs: [],
};

export const useMdgStore = create<MdgStore>((set, get) => ({
  snapshot: null,
  ready: false,

  connect: () => {
    if (!isBridgeAvailable()) {
      set({ready: true});
      return () => undefined;
    }
    const unsubState = addMdgStateListener(next => {
      if (get().snapshot == null || next.seq !== get().snapshot?.seq) {
        set({snapshot: next, ready: true});
      }
    });
    const unsubEvents = addMdgEventListener(event => {
      // Eventos pontuais que afetam a UI do shell.
      if (event.type === 'gameExited') {
        void MdgBridge.refreshLibrary();
      }
    });
    void MdgBridge.getState()
      .then(initial => set({snapshot: initial, ready: true}))
      .catch(() => set({ready: true}));
    return () => {
      unsubState();
      unsubEvents();
    };
  },
}));

/** Snapshot completo (null enquanto o nativo não respondeu). */
export function useSnapshot(): MdgStateSnapshot | null {
  return useMdgStore(state => state.snapshot);
}

/** Snapshot com fallback para o estado vazio (render inicial). */
export function useSnapshotOrDefault(): MdgStateSnapshot {
  return useMdgStore(state => state.snapshot ?? emptySnapshot);
}
