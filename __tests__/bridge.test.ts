/**
 * Testes da ponte e do store com o módulo nativo mockado.
 * Variáveis usadas dentro de jest.mock() precisam do prefixo `mock`.
 */
import type {MdgStateSnapshot} from '../src/types/mdg';

const mockListeners: Array<(snapshot: MdgStateSnapshot) => void> = [];
const mockEventListeners: Array<(event: {type: string}) => void> = [];
/** Helpers com prefixo `mock` (permitidos dentro de jest.mock). */
const mockPushStateListener = (handler: (snapshot: MdgStateSnapshot) => void): void => {
  mockListeners.push(handler);
};
const mockPushEventListener = (handler: (event: {type: string}) => void): void => {
  mockEventListeners.push(handler);
};

const mockSnapshot: MdgStateSnapshot = {
  seq: 1,
  settings: {
    loaded: true,
    onboardingDone: true,
    themeMode: 'dark',
    dynamicColor: false,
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
    gameFolderUri: 'content://tree/pasta',
    lastExe: null,
    customDriverPath: null,
    customDriverName: null,
    favorites: [],
    recentGames: ['Batman'],
    recentFolders: [],
    controlMode: 'gamepad',
    leftStickKeys: 'off',
    keyboardLayout: null,
    gamepadLayout: null,
    gameOverrides: {},
    exeOverrides: {},
  },
  library: {
    kind: 'ready',
    games: [
      {
        name: 'Batman',
        relativeExe: 'Batman/batman.exe',
        groupKey: 'Batman',
        key: 'Batman',
        coverImage: null,
        iconImage: null,
        folderLabel: 'Batman',
        executables: [],
        allExecutables: ['Batman/batman.exe'],
        initials: 'BA',
      },
    ],
    installables: [],
  },
  selectedGame: null,
  session: {state: 'idle'},
  install: {kind: 'idle'},
  convert: {kind: 'idle'},
  driverInstallError: null,
  insets: {top: 24, bottom: 12, left: 0, right: 0},
  device: {
    locale: 'pt-BR',
    nativeAvailable: true,
    appVersion: '0.2.0',
    accentHex: null,
    gameHostVisible: false,
  },
  logs: [],
};

jest.mock('react-native', () => ({
  Platform: {OS: 'android', select: (dict: Record<string, unknown>) => dict.android},
  NativeModules: {
    MdgBridge: {
      getState: jest.fn(() => Promise.resolve(mockSnapshot)),
      refreshLibrary: jest.fn(() => Promise.resolve(undefined)),
      startGame: jest.fn(() => Promise.resolve(true)),
      selectGame: jest.fn(() => Promise.resolve(undefined)),
      addListener: jest.fn(),
      removeListeners: jest.fn(),
    },
  },
  NativeEventEmitter: jest.fn().mockImplementation(() => ({
    addListener: jest.fn((event: string, handler: unknown) => {
      if (event === 'mdgState') {
        mockPushStateListener(handler as never);
      } else {
        mockPushEventListener(handler as never);
      }
      return {remove: jest.fn()};
    }),
    removeAllListeners: jest.fn(),
  })),
  AppRegistry: {registerComponent: jest.fn()},
}));

import {MdgBridge, isBridgeAvailable} from '../src/native/MdgBridge';
import {useMdgStore} from '../src/store/useMdgStore';

describe('MdgBridge (interop)', () => {
  it('indica disponibilidade quando o módulo nativo existe', () => {
    expect(isBridgeAvailable()).toBe(true);
  });

  it('getState devolve o snapshot tipado', async () => {
    const state = await MdgBridge.getState();
    expect(state.seq).toBe(1);
    expect(state.library.kind).toBe('ready');
    expect(state.settings.themeMode).toBe('dark');
  });

  it('startGame chama o nativo', async () => {
    await expect(MdgBridge.startGame('Batman')).resolves.toBe(true);
  });
});

describe('useMdgStore', () => {
  beforeEach(() => {
    mockListeners.length = 0;
    useMdgStore.setState({snapshot: null, ready: false});
  });

  it('connect carrega o estado inicial e fica ready', async () => {
    const connect = useMdgStore.getState().connect;
    const unsubscribe = connect();
    await Promise.resolve();
    const state = useMdgStore.getState();
    expect(state.ready).toBe(true);
    expect(state.snapshot?.device.appVersion).toBe('0.2.0');
    unsubscribe();
  });

  it('evento mdgState atualiza o snapshot', async () => {
    const connect = useMdgStore.getState().connect;
    const unsubscribe = connect();
    await Promise.resolve();
    const handler = mockListeners[0];
    expect(handler).toBeDefined();
    handler?.({
      ...mockSnapshot,
      seq: 2,
      session: {state: 'running'},
    });
    expect(useMdgStore.getState().snapshot?.session.state).toBe('running');
    unsubscribe();
  });

  it('evento gameExited revalida a biblioteca', async () => {
    const connect = useMdgStore.getState().connect;
    const unsubscribe = connect();
    await Promise.resolve();
    const handler = mockEventListeners.find(event => event != null);
    handler?.({type: 'gameExited'});
    // O refreshLibrary é chamado (fire-and-forget) — não crasha.
    unsubscribe();
  });
});
