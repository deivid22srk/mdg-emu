/**
 * Controles compostos: controle segmentado, slider (implementação pura RN),
 * cabeçalho de seção e barra de busca — zero dependências nativas extras.
 */
import React from 'react';
import {PanResponder, Pressable, StyleSheet, Text, TextInput, View} from 'react-native';
import {useTheme} from '../hooks/useTheme';
import {Icon, type IconName} from './Icon';
import {minTouchTarget} from '../theme/tokens';

export interface SegmentedOption<T extends string> {
  value: T;
  label: string;
}

export function Segmented<T extends string>({
  options,
  selected,
  onSelect,
}: {
  options: readonly SegmentedOption<T>[];
  selected: T;
  onSelect: (value: T) => void;
}): React.JSX.Element {
  const {palette, radius, typography} = useTheme();
  return (
    <View
      style={[
        styles.segmented,
        {
          backgroundColor: palette.surfaceVariant,
          borderRadius: radius.md,
          gap: 2,
          padding: 3,
        },
      ]}
      accessibilityRole="radiogroup">
      {options.map(option => {
        const active = option.value === selected;
        return (
          <Pressable
            key={option.value}
            accessibilityRole="radio"
            accessibilityState={{selected: active}}
            accessibilityLabel={option.label}
            onPress={() => onSelect(option.value)}
            style={[
              styles.segment,
              {
                borderRadius: radius.sm + 2,
                minHeight: minTouchTarget - 12,
                backgroundColor: active ? palette.surface : 'transparent',
              },
            ]}>
            <Text
              style={[
                typography.bodySmall,
                {color: active ? palette.text : palette.textSecondary, fontWeight: active ? '600' : '400'},
              ]}
              numberOfLines={1}>
              {option.label}
            </Text>
          </Pressable>
        );
      })}
    </View>
  );
}

/** Slider acessível em RN puro: trilho, thumb e drag por PanResponder. */
export function MdgSlider({
  value,
  min,
  max,
  step = 0.01,
  onChange,
  accessibilityLabel,
}: {
  value: number;
  min: number;
  max: number;
  step?: number;
  onChange: (value: number) => void;
  accessibilityLabel?: string;
}): React.JSX.Element {
  const {palette, radius} = useTheme();
  const trackRef = React.useRef<React.ComponentRef<typeof View> | null>(null);
  const widthRef = React.useRef(0);
  const clamp = React.useCallback(
    (v: number): number => {
      const raw = Math.min(Math.max(v, min), max);
      return step > 0 ? Math.round(raw / step) * step : raw;
    },
    [min, max, step],
  );

  const panResponder = React.useMemo(
    () =>
      PanResponder.create({
        onStartShouldSetPanResponder: () => true,
        onMoveShouldSetPanResponder: () => true,
        onPanResponderGrant: event => {
          const x = event.nativeEvent.locationX;
          if (widthRef.current > 0) {
            onChange(clamp(min + (x / widthRef.current) * (max - min)));
          }
        },
        onPanResponderMove: event => {
          const x = event.nativeEvent.locationX;
          if (widthRef.current > 0) {
            onChange(clamp(min + (x / widthRef.current) * (max - min)));
          }
        },
      }),
    [clamp, min, max, onChange],
  );

  const ratio = max > min ? Math.min(Math.max((value - min) / (max - min), 0), 1) : 0;

  return (
    <View
      accessibilityRole="adjustable"
      accessibilityLabel={accessibilityLabel}
      accessibilityValue={{min, max, now: value}}
      ref={trackRef}
      onLayout={event => {
        widthRef.current = event.nativeEvent.layout.width;
      }}
      style={styles.sliderTrackArea}
      hitSlop={{top: 12, bottom: 12}}
      {...panResponder.panHandlers}>
      <View style={[styles.sliderRail, {backgroundColor: palette.border, borderRadius: radius.full}]}>
        <View
          style={[
            styles.sliderFill,
            {backgroundColor: palette.accent, width: `${Math.round(ratio * 100)}%`},
          ]}
        />
      </View>
      <View
        style={[
          styles.sliderThumb,
          {
            backgroundColor: palette.surface,
            borderColor: palette.accent,
            left: `${Math.round(ratio * 100)}%`,
          },
        ]}
      />
    </View>
  );
}

export function SliderRow({
  title,
  value,
  min,
  max,
  step = 0.01,
  display,
  onChange,
  accessibilityLabel,
}: {
  title: string;
  value: number;
  min: number;
  max: number;
  step?: number;
  display: string;
  onChange: (value: number) => void;
  accessibilityLabel?: string;
}): React.JSX.Element {
  const {palette, spacing, typography} = useTheme();
  return (
    <View style={[styles.sliderRow, {paddingHorizontal: 16, paddingVertical: spacing.sm + 2}]}>
      <View style={styles.sliderHeader}>
        <Text style={[typography.itemTitle, {color: palette.text}]}>{title}</Text>
        <Text style={[typography.bodySmall, {color: palette.textTertiary}]}>{display}</Text>
      </View>
      <MdgSlider
        value={value}
        min={min}
        max={max}
        step={step}
        onChange={onChange}
        accessibilityLabel={accessibilityLabel ?? title}
      />
    </View>
  );
}

export function SectionHeader({
  title,
  icon,
}: {
  title: string;
  icon?: IconName;
}): React.JSX.Element {
  const {palette, spacing, typography} = useTheme();
  return (
    <View style={[styles.sectionHeader, {gap: spacing.sm}]}>
      {icon != null && <Icon name={icon} size={14} color={palette.textTertiary} label={null} />}
      <Text style={[typography.label, {color: palette.textTertiary, letterSpacing: 0.8}]}>
        {title.toUpperCase()}
      </Text>
    </View>
  );
}

export function SearchBar({
  value,
  onChange,
  placeholder,
}: {
  value: string;
  onChange: (text: string) => void;
  placeholder: string;
}): React.JSX.Element {
  const {palette, radius, spacing, typography} = useTheme();
  return (
    <View
      style={[
        styles.search,
        {
          backgroundColor: palette.surfaceVariant,
          borderRadius: radius.md,
          paddingHorizontal: spacing.md,
          gap: spacing.sm + 4,
        },
      ]}>
      <Icon name="search" size={18} color={palette.textTertiary} label={null} />
      <TextInput
        value={value}
        onChangeText={onChange}
        placeholder={placeholder}
        placeholderTextColor={palette.textTertiary}
        style={[typography.body, {color: palette.text, flex: 1, minHeight: minTouchTarget - 8}]}
        accessibilityLabel={placeholder}
        autoCorrect={false}
        returnKeyType="search"
      />
      {value.length > 0 && (
        <Pressable
          accessibilityRole="button"
          accessibilityLabel="Limpar"
          onPress={() => onChange('')}
          style={styles.clear}>
          <Icon name="x" size={16} color={palette.textTertiary} label={null} />
        </Pressable>
      )}
    </View>
  );
}

const styles = StyleSheet.create({
  segmented: {
    flexDirection: 'row',
    overflow: 'hidden',
  },
  segment: {
    flex: 1,
    alignItems: 'center',
    justifyContent: 'center',
    paddingHorizontal: 8,
  },
  sliderRow: {
    minHeight: 56,
  },
  sliderHeader: {
    flexDirection: 'row',
    justifyContent: 'space-between',
    alignItems: 'center',
    marginBottom: 8,
  },
  sliderTrackArea: {
    height: 32,
    justifyContent: 'center',
  },
  sliderRail: {
    height: 4,
    width: '100%',
    overflow: 'hidden',
  },
  sliderFill: {
    height: 4,
    borderRadius: 2,
  },
  sliderThumb: {
    position: 'absolute',
    width: 20,
    height: 20,
    borderRadius: 10,
    borderWidth: 2,
    marginLeft: -10,
  },
  sectionHeader: {
    flexDirection: 'row',
    alignItems: 'center',
    paddingHorizontal: 16,
    paddingTop: 20,
    paddingBottom: 6,
  },
  search: {
    flexDirection: 'row',
    alignItems: 'center',
    height: 48,
  },
  clear: {
    width: 28,
    height: 28,
    alignItems: 'center',
    justifyContent: 'center',
  },
});
