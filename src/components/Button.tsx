/**
 * Botões do app: primário (accent), tonal (accentSoft) e ghost (texto).
 * Área de toque >= 48dp, feedback tátil e acessibilidade.
 */
import React from 'react';
import {
  ActivityIndicator,
  Pressable,
  StyleSheet,
  Text,
  Vibration,
  type ViewStyle,
} from 'react-native';
import {useTheme} from '../hooks/useTheme';
import {Icon, type IconName} from './Icon';

export interface ButtonProps {
  title: string;
  onPress: () => void;
  variant?: 'primary' | 'tonal' | 'ghost' | 'danger';
  icon?: IconName;
  disabled?: boolean;
  loading?: boolean;
  haptic?: boolean;
  accessibilityLabel?: string;
  style?: ViewStyle;
  compact?: boolean;
}

export function Button({
  title,
  onPress,
  variant = 'primary',
  icon,
  disabled = false,
  loading = false,
  haptic = false,
  accessibilityLabel,
  style,
  compact = false,
}: ButtonProps): React.JSX.Element {
  const {palette, radius, spacing, typography} = useTheme();

  const colors = (() => {
    switch (variant) {
      case 'primary':
        return {bg: palette.accent, fg: palette.onAccent, border: 'transparent'};
      case 'tonal':
        return {bg: palette.accentSoft, fg: palette.accent, border: 'transparent'};
      case 'ghost':
        return {bg: 'transparent', fg: palette.accent, border: 'transparent'};
      case 'danger':
        return {bg: palette.errorContainer, fg: palette.error, border: 'transparent'};
      default:
        return {bg: palette.accent, fg: palette.onAccent, border: 'transparent'};
    }
  })();

  const height = compact ? 40 : 48;

  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={accessibilityLabel ?? title}
      accessibilityState={{disabled: disabled || loading}}
      disabled={disabled || loading}
      onPress={() => {
        if (haptic) {
          Vibration.vibrate(10);
        }
        onPress();
      }}
      style={({pressed}) => [
        styles.base,
        {
          backgroundColor: colors.bg,
          borderColor: colors.border,
          borderRadius: radius.md,
          height,
          paddingHorizontal: compact ? spacing.sm + 6 : spacing.md + 4,
          opacity: disabled ? 0.45 : pressed ? 0.85 : 1,
          gap: spacing.xs + 4,
        },
        style,
      ]}>
      {loading ? (
        <ActivityIndicator size="small" color={colors.fg} />
      ) : (
        icon != null && <Icon name={icon} size={compact ? 16 : 18} color={colors.fg} />
      )}
      <Text
        style={[
          typography.itemTitle,
          {color: colors.fg, fontSize: compact ? 14 : 16, fontWeight: '600'},
        ]}
        numberOfLines={1}>
        {title}
      </Text>
    </Pressable>
  );
}

const styles = StyleSheet.create({
  base: {
    flexDirection: 'row',
    alignItems: 'center',
    justifyContent: 'center',
  },
});
