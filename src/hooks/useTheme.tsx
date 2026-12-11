/**
 * Contexto de tema: resolve o modo (sistema/claro/escuro/AMOLED) combinando
 * `useColorScheme` com a preferência do usuário e aplica o acento dinâmico
 * (Material You) vindo do snapshot nativo.
 */
import React, {createContext, useContext, useMemo} from 'react';
import {useColorScheme} from 'react-native';
import {
  amoledPalette,
  applyAccent,
  darkPalette,
  lightPalette,
  type Palette,
} from '../theme/palette';
import {spacing, radius, typography, elevation} from '../theme/tokens';
import type {ThemeMode} from '../types/mdg';
import {useSnapshotOrDefault} from '../store/useMdgStore';

export interface MdgTheme {
  readonly palette: Palette;
  readonly spacing: typeof spacing;
  readonly radius: typeof radius;
  readonly typography: typeof typography;
  readonly elevation: typeof elevation;
}

const ThemeContext = createContext<MdgTheme | null>(null);

/** Aplica o modo escolhido ao scheme do sistema e devolve a paleta. */
export function resolvePalette(
  mode: ThemeMode,
  systemScheme: 'light' | 'dark' | null | undefined,
): Palette {
  switch (mode) {
    case 'light':
      return lightPalette;
    case 'dark':
      return darkPalette;
    case 'amoled':
      return amoledPalette;
    default:
      return systemScheme === 'dark' ? darkPalette : lightPalette;
  }
}

export function MdgThemeProvider({children}: {children: React.ReactNode}) {
  const systemScheme = useColorScheme();
  const snapshot = useSnapshotOrDefault();
  const themeMode = snapshot.settings.themeMode;
  const dynamicColor = snapshot.settings.dynamicColor;
  const accentHex = snapshot.device.accentHex;

  const theme = useMemo<MdgTheme>(() => {
    let palette = resolvePalette(themeMode, systemScheme);
    if (dynamicColor) {
      palette = applyAccent(palette, accentHex);
    }
    return {palette, spacing, radius, typography, elevation};
  }, [themeMode, systemScheme, dynamicColor, accentHex]);

  return <ThemeContext.Provider value={theme}>{children}</ThemeContext.Provider>;
}

/** Hook principal de tema. Todo componente visual o consome. */
export function useTheme(): MdgTheme {
  const theme = useContext(ThemeContext);
  if (theme == null) {
    throw new Error('useTheme deve ser usado dentro de MdgThemeProvider');
  }
  return theme;
}
