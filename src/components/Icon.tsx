/**
 * Ícones de um único conjunto (Feather, MIT) renderizados via
 * react-native-svg. Cada ícone é uma lista de primitivas 24x24 com stroke
 * de 2px — visual consistente e minimalista em qualquer densidade de tela.
 */
import React from 'react';
import Svg, {Circle, Line, Path, Polygon, Polyline, Rect} from 'react-native-svg';

type Primitive =
  | {t: 'path'; d: string}
  | {t: 'circle'; cx: number; cy: number; r: number; fill?: boolean}
  | {t: 'line'; x1: number; y1: number; x2: number; y2: number}
  | {t: 'polyline'; points: string}
  | {t: 'polygon'; points: string}
  | {t: 'rect'; x: number; y: number; w: number; h: number; rx?: number};

const ICONS: Record<string, readonly Primitive[]> = {
  home: [
    {t: 'path', d: 'M3 9l9-7 9 7v11a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z'},
    {t: 'polyline', points: '9 22 9 12 15 12 15 22'},
  ],
  settings: [
    {t: 'circle', cx: 12, cy: 12, r: 3},
    {
      t: 'path',
      d: 'M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 0 1 0 2.83 2 2 0 0 1-2.83 0l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 0 1-2 2 2 2 0 0 1-2-2v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 0 1-2.83 0 2 2 0 0 1 0-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 0 1-2-2 2 2 0 0 1 2-2h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 0 1 0-2.83 2 2 0 0 1 2.83 0l.06.06a1.65 1.65 0 0 0 1.82.33H9a1.65 1.65 0 0 0 1-1.51V3a2 2 0 0 1 2-2 2 2 0 0 1 2 2v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 0 1 2.83 0 2 2 0 0 1 0 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82V9a1.65 1.65 0 0 0 1.51 1H21a2 2 0 0 1 2 2 2 2 0 0 1-2 2h-.09a1.65 1.65 0 0 0-1.51 1z',
    },
  ],
  search: [
    {t: 'circle', cx: 11, cy: 11, r: 8},
    {t: 'line', x1: 21, y1: 21, x2: 16.65, y2: 16.65},
  ],
  star: [{t: 'polygon', points: '12 2 15.09 8.26 22 9.27 17 14.14 18.18 21.02 12 17.77 5.82 21.02 7 14.14 2 9.27 8.91 8.26 12 2'}],
  play: [{t: 'polygon', points: '5 3 19 12 5 21 5 3'}],
  folder: [
    {t: 'path', d: 'M22 19a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h5l2 3h9a2 2 0 0 1 2 2z'},
  ],
  'folder-plus': [
    {t: 'path', d: 'M22 19a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h5l2 3h9a2 2 0 0 1 2 2z'},
    {t: 'line', x1: 12, y1: 11, x2: 12, y2: 17},
    {t: 'line', x1: 9, y1: 14, x2: 15, y2: 14},
  ],
  x: [
    {t: 'line', x1: 18, y1: 6, x2: 6, y2: 18},
    {t: 'line', x1: 6, y1: 6, x2: 18, y2: 18},
  ],
  'chevron-right': [{t: 'polyline', points: '9 18 15 12 9 6'}],
  'chevron-left': [{t: 'polyline', points: '15 18 9 12 15 6'}],
  'chevron-down': [{t: 'polyline', points: '6 9 12 15 18 9'}],
  'chevron-up': [{t: 'polyline', points: '18 15 12 9 6 15'}],
  'arrow-left': [
    {t: 'line', x1: 19, y1: 12, x2: 5, y2: 12},
    {t: 'polyline', points: '12 19 5 12 12 5'},
  ],
  'rotate-cw': [
    {t: 'polyline', points: '23 4 23 10 17 10'},
    {t: 'path', d: 'M20.49 15a9 9 0 1 1-2.12-9.36L23 10'},
  ],
  'trash-2': [
    {t: 'polyline', points: '3 6 5 6 21 6'},
    {t: 'path', d: 'M19 6v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6m3 0V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2'},
    {t: 'line', x1: 10, y1: 11, x2: 10, y2: 17},
    {t: 'line', x1: 14, y1: 11, x2: 14, y2: 17},
  ],
  info: [
    {t: 'circle', cx: 12, cy: 12, r: 10},
    {t: 'line', x1: 12, y1: 16, x2: 12, y2: 12},
    {t: 'line', x1: 12, y1: 8, x2: 12.01, y2: 8},
  ],
  cpu: [
    {t: 'rect', x: 4, y: 4, w: 16, h: 16, rx: 2},
    {t: 'rect', x: 9, y: 9, w: 6, h: 6},
    {t: 'line', x1: 9, y1: 1, x2: 9, y2: 4},
    {t: 'line', x1: 15, y1: 1, x2: 15, y2: 4},
    {t: 'line', x1: 9, y1: 20, x2: 9, y2: 23},
    {t: 'line', x1: 15, y1: 20, x2: 15, y2: 23},
    {t: 'line', x1: 20, y1: 9, x2: 23, y2: 9},
    {t: 'line', x1: 20, y1: 14, x2: 23, y2: 14},
    {t: 'line', x1: 20, y1: 19, x2: 23, y2: 19},
    {t: 'line', x1: 4, y1: 9, x2: 1, y2: 9},
    {t: 'line', x1: 4, y1: 14, x2: 1, y2: 14},
    {t: 'line', x1: 4, y1: 19, x2: 1, y2: 19},
  ],
  monitor: [
    {t: 'rect', x: 2, y: 3, w: 20, h: 14, rx: 2},
    {t: 'line', x1: 8, y1: 21, x2: 16, y2: 21},
    {t: 'line', x1: 12, y1: 17, x2: 12, y2: 21},
  ],
  sliders: [
    {t: 'line', x1: 4, y1: 21, x2: 4, y2: 14},
    {t: 'line', x1: 4, y1: 10, x2: 4, y2: 3},
    {t: 'line', x1: 12, y1: 21, x2: 12, y2: 12},
    {t: 'line', x1: 12, y1: 8, x2: 12, y2: 3},
    {t: 'line', x1: 20, y1: 21, x2: 20, y2: 16},
    {t: 'line', x1: 20, y1: 12, x2: 20, y2: 3},
    {t: 'line', x1: 1, y1: 14, x2: 7, y2: 14},
    {t: 'line', x1: 9, y1: 8, x2: 15, y2: 8},
    {t: 'line', x1: 17, y1: 16, x2: 23, y2: 16},
  ],
  plus: [
    {t: 'line', x1: 12, y1: 5, x2: 12, y2: 19},
    {t: 'line', x1: 5, y1: 12, x2: 19, y2: 12},
  ],
  image: [
    {t: 'rect', x: 3, y: 3, w: 18, h: 18, rx: 2},
    {t: 'circle', cx: 8.5, cy: 8.5, r: 1.5},
    {t: 'polyline', points: '21 15 16 10 5 21'},
  ],
  check: [{t: 'polyline', points: '20 6 9 17 4 12'}],
  'alert-circle': [
    {t: 'circle', cx: 12, cy: 12, r: 10},
    {t: 'line', x1: 12, y1: 8, x2: 12, y2: 12},
    {t: 'line', x1: 12, y1: 16, x2: 12.01, y2: 16},
  ],
  clock: [
    {t: 'circle', cx: 12, cy: 12, r: 10},
    {t: 'polyline', points: '12 6 12 12 16 14'},
  ],
  archive: [
    {t: 'polyline', points: '21 8 21 21 3 21 3 8'},
    {t: 'rect', x: 1, y: 3, w: 22, h: 5, rx: 1},
    {t: 'line', x1: 10, y1: 12, x2: 14, y2: 12},
  ],
  disc: [
    {t: 'circle', cx: 12, cy: 12, r: 10},
    {t: 'circle', cx: 12, cy: 12, r: 3},
  ],
  layers: [
    {t: 'polygon', points: '12 2 2 7 12 12 22 7 12 2'},
    {t: 'polyline', points: '2 17 12 22 22 17'},
    {t: 'polyline', points: '2 12 12 17 22 12'},
  ],
  eye: [
    {t: 'path', d: 'M1 12s4-8 11-8 11 8 11 8-4 8-11 8-11-8-11-8z'},
    {t: 'circle', cx: 12, cy: 12, r: 3},
  ],
  'edit-3': [
    {t: 'path', d: 'M12 20h9'},
    {t: 'path', d: 'M16.5 3.5a2.121 2.121 0 0 1 3 3L7 19l-4 1 1-4L16.5 3.5z'},
  ],
  gamepad: [
    {t: 'path', d: 'M6 11.5h4M8 9.5v4'},
    {t: 'circle', cx: 15.5, cy: 10.5, r: 0.5, fill: true},
    {t: 'circle', cx: 17.5, cy: 13, r: 0.5, fill: true},
    {t: 'path', d: 'M7 6h10a5 5 0 0 1 5 5v3.5a3.5 3.5 0 0 1-6.3 2.1L14.4 15H9.6l-1.3 1.6A3.5 3.5 0 0 1 2 14.5V11a5 5 0 0 1 5-5z'},
  ],
  keyboard: [
    {t: 'rect', x: 2, y: 6, w: 20, h: 12, rx: 2},
    {t: 'line', x1: 6, y1: 10, x2: 6.01, y2: 10},
    {t: 'line', x1: 10, y1: 10, x2: 10.01, y2: 10},
    {t: 'line', x1: 14, y1: 10, x2: 14.01, y2: 10},
    {t: 'line', x1: 18, y1: 10, x2: 18.01, y2: 10},
    {t: 'line', x1: 7, y1: 14, x2: 17, y2: 14},
  ],
  zap: [{t: 'polygon', points: '13 2 3 14 12 14 11 22 21 10 12 10 13 2'}],
  save: [
    {t: 'path', d: 'M19 21H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h11l5 5v11a2 2 0 0 1-2 2z'},
    {t: 'polyline', points: '17 21 17 13 7 13 7 21'},
    {t: 'polyline', points: '7 3 7 8 15 8 15 3'},
  ],
  moon: [{t: 'path', d: 'M21 12.79A9 9 0 1 1 11.21 3 7 7 0 0 0 21 12.79z'}],
  sun: [
    {t: 'circle', cx: 12, cy: 12, r: 5},
    {t: 'line', x1: 12, y1: 1, x2: 12, y2: 3},
    {t: 'line', x1: 12, y1: 21, x2: 12, y2: 23},
    {t: 'line', x1: 4.22, y1: 4.22, x2: 5.64, y2: 5.64},
    {t: 'line', x1: 18.36, y1: 18.36, x2: 19.78, y2: 19.78},
    {t: 'line', x1: 1, y1: 12, x2: 3, y2: 12},
    {t: 'line', x1: 21, y1: 12, x2: 23, y2: 12},
    {t: 'line', x1: 4.22, y1: 19.78, x2: 5.64, y2: 18.36},
    {t: 'line', x1: 18.36, y1: 5.64, x2: 19.78, y2: 4.22},
  ],
  'hard-drive': [
    {t: 'line', x1: 22, y1: 12, x2: 2, y2: 12},
    {t: 'path', d: 'M5.45 5.11 2 12v6a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2v-6l-3.45-6.89A2 2 0 0 0 16.76 4H7.24a2 2 0 0 0-1.79 1.11z'},
    {t: 'line', x1: 6, y1: 16, x2: 6.01, y2: 16},
    {t: 'line', x1: 10, y1: 16, x2: 10.01, y2: 16},
  ],
  'more-vertical': [
    {t: 'circle', cx: 12, cy: 12, r: 1, fill: true},
    {t: 'circle', cx: 12, cy: 5, r: 1, fill: true},
    {t: 'circle', cx: 12, cy: 19, r: 1, fill: true},
  ],
  'grip-vertical': [
    {t: 'circle', cx: 9, cy: 12, r: 1, fill: true},
    {t: 'circle', cx: 9, cy: 5, r: 1, fill: true},
    {t: 'circle', cx: 9, cy: 19, r: 1, fill: true},
    {t: 'circle', cx: 15, cy: 12, r: 1, fill: true},
    {t: 'circle', cx: 15, cy: 5, r: 1, fill: true},
    {t: 'circle', cx: 15, cy: 19, r: 1, fill: true},
  ],
  move: [
    {t: 'polyline', points: '5 9 2 12 5 15'},
    {t: 'polyline', points: '9 5 12 2 15 5'},
    {t: 'polyline', points: '15 19 12 22 9 19'},
    {t: 'polyline', points: '19 9 22 12 19 15'},
    {t: 'line', x1: 2, y1: 12, x2: 22, y2: 12},
    {t: 'line', x1: 12, y1: 2, x2: 12, y2: 22},
  ],
  box: [
    {t: 'path', d: 'M21 16V8a2 2 0 0 0-1-1.73l-7-4a2 2 0 0 0-2 0l-7 4A2 2 0 0 0 3 8v8a2 2 0 0 0 1 1.73l7 4a2 2 0 0 0 2 0l7-4A2 2 0 0 0 21 16z'},
    {t: 'polyline', points: '3.27 6.96 12 12.01 20.73 6.96'},
    {t: 'line', x1: 12, y1: 22.08, x2: 12, y2: 12},
  ],
  terminal: [
    {t: 'polyline', points: '4 17 10 11 4 5'},
    {t: 'line', x1: 12, y1: 19, x2: 20, y2: 19},
  ],
  shield: [{t: 'path', d: 'M12 22s8-4 8-10V5l-8-3-8 3v7c0 6 8 10 8 10z'}],
  globe: [
    {t: 'circle', cx: 12, cy: 12, r: 10},
    {t: 'line', x1: 2, y1: 12, x2: 22, y2: 12},
    {t: 'path', d: 'M12 2a15.3 15.3 0 0 1 4 10 15.3 15.3 0 0 1-4 10 15.3 15.3 0 0 1-4-10 15.3 15.3 0 0 1 4-10z'},
  ],
  grid: [
    {t: 'rect', x: 3, y: 3, w: 7, h: 7, rx: 1},
    {t: 'rect', x: 14, y: 3, w: 7, h: 7, rx: 1},
    {t: 'rect', x: 14, y: 14, w: 7, h: 7, rx: 1},
    {t: 'rect', x: 3, y: 14, w: 7, h: 7, rx: 1},
  ],
  list: [
    {t: 'line', x1: 8, y1: 6, x2: 21, y2: 6},
    {t: 'line', x1: 8, y1: 12, x2: 21, y2: 12},
    {t: 'line', x1: 8, y1: 18, x2: 21, y2: 18},
    {t: 'line', x1: 3, y1: 6, x2: 3.01, y2: 6},
    {t: 'line', x1: 3, y1: 12, x2: 3.01, y2: 12},
    {t: 'line', x1: 3, y1: 18, x2: 3.01, y2: 18},
  ],
};

export type IconName = keyof typeof ICONS | (string & {});

export interface IconProps {
  name: IconName;
  size?: number;
  color?: string;
  /** Acessibilidade: nome legível. Ícones decorativos usam null. */
  label?: string | null;
}

export function Icon({name, size = 20, color = '#17181C', label = null}: IconProps): React.JSX.Element {
  const primitives = ICONS[name];
  if (primitives == null) {
    // Ícone desconhecido: círculo vazio discreto (nunca crasha a UI).
    return (
      <Svg width={size} height={size} viewBox="0 0 24 24" accessible={label != null} aria-label={label ?? undefined}>
        <Circle cx={12} cy={12} r={9} stroke={color} strokeWidth={2} fill="none" />
      </Svg>
    );
  }
  return (
    <Svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      accessible={label != null}
      aria-label={label ?? undefined}>
      {primitives.map((p, i) => {
        switch (p.t) {
          case 'path':
            return <Path key={i} d={p.d} stroke={color} strokeWidth={2} strokeLinecap="round" strokeLinejoin="round" fill="none" />;
          case 'circle':
            return (
              <Circle
                key={i}
                cx={p.cx}
                cy={p.cy}
                r={p.r}
                stroke={p.fill ? 'none' : color}
                strokeWidth={2}
                fill={p.fill ? color : 'none'}
              />
            );
          case 'line':
            return <Line key={i} x1={p.x1} y1={p.y1} x2={p.x2} y2={p.y2} stroke={color} strokeWidth={2} strokeLinecap="round" />;
          case 'polyline':
            return (
              <Polyline
                key={i}
                points={p.points}
                stroke={color}
                strokeWidth={2}
                strokeLinecap="round"
                strokeLinejoin="round"
                fill="none"
              />
            );
          case 'polygon':
            return (
              <Polygon
                key={i}
                points={p.points}
                stroke={color}
                strokeWidth={2}
                strokeLinecap="round"
                strokeLinejoin="round"
                fill="none"
              />
            );
          case 'rect':
            return <Rect key={i} x={p.x} y={p.y} width={p.w} height={p.h} rx={p.rx ?? 0} stroke={color} strokeWidth={2} fill="none" />;
          default:
            return null;
        }
      })}
    </Svg>
  );
}
