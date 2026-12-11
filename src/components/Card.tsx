/**
 * Cartão: superfície arredondada com borda fina e sombra sutil.
 */
import React from 'react';
import {Pressable, StyleSheet, Text, View, type ViewStyle} from 'react-native';
import {useTheme} from '../hooks/useTheme';
import {Icon, type IconName} from './Icon';

export interface CardProps {
  children: React.ReactNode;
  onPress?: () => void;
  style?: ViewStyle;
  accessibilityLabel?: string;
}

export function Card({children, onPress, style, accessibilityLabel}: CardProps): React.JSX.Element {
  const {palette, radius} = useTheme();
  const inner = [
    styles.base,
    {
      backgroundColor: palette.surface,
      borderColor: palette.border,
      borderRadius: radius.lg,
    },
    style,
  ];
  if (onPress != null) {
    return (
      <Pressable
        accessibilityRole="button"
        accessibilityLabel={accessibilityLabel}
        onPress={onPress}
        style={({pressed}) => [...inner, {opacity: pressed ? 0.92 : 1}]}>
        {children}
      </Pressable>
    );
  }
  return <View style={inner}>{children}</View>;
}

/** Cabeçalho de seção dentro de um cartão (ícone + título + opcional info). */
export function CardHeader({
  icon,
  title,
  trailing,
}: {
  icon: IconName;
  title: string;
  trailing?: string;
}): React.JSX.Element {
  const {palette, spacing, typography} = useTheme();
  return (
    <View style={[styles.header, {gap: spacing.sm + 4}]}>
      <Icon name={icon} size={18} color={palette.accent} label={null} />
      <Text style={[typography.itemTitle, {color: palette.text, flex: 1}]} numberOfLines={1}>
        {title}
      </Text>
      {trailing != null && (
        <Text style={[typography.bodySmall, {color: palette.textTertiary}]} numberOfLines={1}>
          {trailing}
        </Text>
      )}
    </View>
  );
}

const styles = StyleSheet.create({
  base: {
    borderWidth: 1,
  },
  header: {
    flexDirection: 'row',
    alignItems: 'center',
    padding: 16,
    paddingBottom: 4,
  },
});
