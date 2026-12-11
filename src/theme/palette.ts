/**
 * Paleta enxuta: 1 acento + neutros, em três modos (claro, escuro, AMOLED).
 * Os valores seguem a hierarquia tipográfica do app Compose (M3) traduzida
 * para uma linguagem mais minimalista.
 */

export interface Palette {
  readonly mode: 'light' | 'dark';
  /** Fundo da tela (longe do surface). */
  readonly background: string;
  /** Cartões, sheets, barras. */
  readonly surface: string;
  /** Variante mais baixa (avatar, placeholders). */
  readonly surfaceVariant: string;
  readonly text: string;
  readonly textSecondary: string;
  readonly textTertiary: string;
  readonly border: string;
  readonly accent: string;
  readonly onAccent: string;
  readonly accentSoft: string;
  readonly error: string;
  readonly onError: string;
  readonly errorContainer: string;
  readonly warning: string;
  /** Preto puro para overlays sobre o jogo (inalterado entre temas). */
  readonly scrim: string;
}

export const lightPalette: Palette = {
  mode: 'light',
  background: '#FAFAF7',
  surface: '#FFFFFF',
  surfaceVariant: '#F1F0EC',
  text: '#17181C',
  textSecondary: '#5D6470',
  textTertiary: '#8A909B',
  border: '#E5E3DD',
  accent: '#4F46E5',
  onAccent: '#FFFFFF',
  accentSoft: 'rgba(79, 70, 229, 0.10)',
  error: '#B3261E',
  onError: '#FFFFFF',
  errorContainer: '#FCE8E6',
  warning: '#B45309',
  scrim: 'rgba(0, 0, 0, 0.72)',
};

export const darkPalette: Palette = {
  mode: 'dark',
  background: '#0E1013',
  surface: '#171A1F',
  surfaceVariant: '#22262D',
  text: '#F2F3F5',
  textSecondary: '#A6ACB8',
  textTertiary: '#737A86',
  border: '#262A31',
  accent: '#8B94F8',
  onAccent: '#0E1013',
  accentSoft: 'rgba(139, 148, 248, 0.14)',
  error: '#F2B8B5',
  onError: '#3B0A08',
  errorContainer: '#3B1210',
  warning: '#F0B454',
  scrim: 'rgba(0, 0, 0, 0.72)',
};

/** AMOLED: mesmo neutros do escuro com fundo/superfície pretos. */
export const amoledPalette: Palette = {
  ...darkPalette,
  background: '#000000',
  surface: '#0B0C0F',
  surfaceVariant: '#171A1F',
  border: '#1E2127',
};

/** Acento dinâmico (Material You) aplicado por cima da paleta base. */
export function applyAccent(palette: Palette, accentHex: string | null): Palette {
  if (accentHex == null || accentHex.length === 0) {
    return palette;
  }
  const isDark = palette.mode === 'dark';
  // Escurece/esclarece o acento dinâmico para manter contraste no fundo.
  const accent = isDark ? lighten(accentHex, 0.22) : darken(accentHex, 0.12);
  return {
    ...palette,
    accent,
    accentSoft: isDark
      ? 'rgba(255, 255, 255, 0.10)'
      : 'rgba(0, 0, 0, 0.06)',
  };
}

/** Clareia (#RRGGBB) pelo fator amount (0..1) em direção ao branco. */
export function lighten(hex: string, amount: number): string {
  const rgb = parseHex(hex);
  if (rgb == null) {
    return hex;
  }
  const mix = (c: number) => Math.round(c + (255 - c) * amount);
  return toHex(mix(rgb[0]), mix(rgb[1]), mix(rgb[2]));
}

/** Escurece (#RRGGBB) pelo fator amount (0..1) em direção ao preto. */
export function darken(hex: string, amount: number): string {
  const rgb = parseHex(hex);
  if (rgb == null) {
    return hex;
  }
  const mix = (c: number) => Math.round(c * (1 - amount));
  return toHex(mix(rgb[0]), mix(rgb[1]), mix(rgb[2]));
}

/** Luminância relativa aproximada (WCAG) para checagens de contraste. */
export function relativeLuminance(hex: string): number {
  const rgb = parseHex(hex);
  if (rgb == null) {
    return 0;
  }
  const srgb = rgb.map(c => {
    const v = c / 255;
    return v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4;
  });
  const r = srgb[0] ?? 0;
  const g = srgb[1] ?? 0;
  const b = srgb[2] ?? 0;
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

function parseHex(hex: string): [number, number, number] | null {
  const clean = hex.replace('#', '');
  const full =
    clean.length === 3
      ? clean
          .split('')
          .map(c => c + c)
          .join('')
      : clean;
  if (full.length !== 6 || /[^0-9a-fA-F]/.test(full)) {
    return null;
  }
  return [
    parseInt(full.slice(0, 2), 16),
    parseInt(full.slice(2, 4), 16),
    parseInt(full.slice(4, 6), 16),
  ];
}

function toHex(r: number, g: number, b: number): string {
  const part = (c: number) => c.toString(16).padStart(2, '0');
  return `#${part(r)}${part(g)}${part(b)}`;
}
