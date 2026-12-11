/**
 * Item de lista: ícone + título + subtítulo + trailing (valor/controle).
 * Alvo de toque >= 48dp; usada nas Configurações, Pastas, Detalhes etc.
 */
import React from 'react';
import {Pressable, StyleSheet, Switch as RNCounterpart, Text, View} from 'react-native';
import {useTheme} from '../hooks/useTheme';
import {Icon, type IconName} from './Icon';

export interface ListItemProps {
  title: string;
  subtitle?: string;
  icon?: IconName;
  onPress?: () => void;
  /** Valor textual à direita (ex.: "JIT", "60"). */
  value?: string;
  /** Switch embutido (sobrepõe onPress/value). */
  switchValue?: boolean;
  onSwitchChange?: (value: boolean) => void;
  danger?: boolean;
  disabled?: boolean;
  accessibilityLabel?: string;
}

export function ListItem({
  title,
  subtitle,
  icon,
  onPress,
  value,
  switchValue,
  onSwitchChange,
  danger = false,
  disabled = false,
  accessibilityLabel,
}: ListItemProps): React.JSX.Element {
  const {palette, spacing, typography, radius} = useTheme();

  const contentColor = danger ? palette.error : palette.text;
  const secondaryColor = danger ? palette.error : palette.textSecondary;

  const body = (
    <View style={[styles.inner, {gap: spacing.md, paddingVertical: spacing.sm + 4}]}>
      {icon != null && (
        <View style={styles.iconBox}>
          <Icon name={icon} size={19} color={danger ? palette.error : palette.accent} label={null} />
        </View>
      )}
      <View style={styles.texts}>
        <Text style={[typography.itemTitle, {color: contentColor}]} numberOfLines={1}>
          {title}
        </Text>
        {subtitle != null && subtitle.length > 0 && (
          <Text style={[typography.bodySmall, {color: secondaryColor, marginTop: 2}]}>
            {subtitle}
          </Text>
        )}
      </View>
      {switchValue != null && onSwitchChange != null ? (
        <RNCounterpart
          value={switchValue}
          onValueChange={onSwitchChange}
          disabled={disabled}
          trackColor={{false: palette.border, true: palette.accent}}
          thumbColor={palette.surface}
          accessibilityLabel={accessibilityLabel ?? title}
        />
      ) : value != null && value.length > 0 ? (
        <Text style={[typography.body, {color: palette.textTertiary}]} numberOfLines={1}>
          {value}
        </Text>
      ) : onPress != null && !disabled ? (
        <Icon name="chevron-right" size={18} color={palette.textTertiary} label={null} />
      ) : null}
    </View>
  );

  const touchable = onPress != null && switchValue == null && !disabled;
  return (
    <View style={{borderRadius: radius.md, overflow: 'hidden'}}>
      {touchable ? (
        <Pressable
          accessibilityRole="button"
          accessibilityLabel={accessibilityLabel ?? title}
          onPress={onPress}
          style={({pressed}) => [{opacity: pressed ? 0.6 : 1, minHeight: 48}]}>
          {body}
        </Pressable>
      ) : (
        <View style={{minHeight: 48}}>{body}</View>
      )}
    </View>
  );
}

const styles = StyleSheet.create({
  inner: {
    flexDirection: 'row',
    alignItems: 'center',
    paddingHorizontal: 16,
    minHeight: 48,
  },
  iconBox: {
    width: 28,
    alignItems: 'center',
  },
  texts: {
    flex: 1,
  },
});
