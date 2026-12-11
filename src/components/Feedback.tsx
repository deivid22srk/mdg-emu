/**
 * Feedback visual: barra de progresso linear, estados vazios, carregando e
 * erro. Textos sempre do resources via `t()`.
 */
import React from 'react';
import {StyleSheet, Text, View} from 'react-native';
import {useTheme} from '../hooks/useTheme';
import {t} from '../native/MdgStrings';
import {Icon} from './Icon';
import {radius} from '../theme/tokens';

export function ProgressBar({
  ratio,
  label,
}: {
  ratio: number;
  label?: string;
}): React.JSX.Element {
  const {palette} = useTheme();
  const pct = Math.round(Math.min(Math.max(ratio, 0), 1) * 100);
  return (
    <View accessible={true} accessibilityLabel={label ?? t('progress')}>
      <View style={[styles.progressRail, {backgroundColor: palette.border, borderRadius: radius.full}]}>
        <View
          style={[
            styles.progressFill,
            {backgroundColor: palette.accent, width: `${pct}%`, borderRadius: radius.full},
          ]}
        />
      </View>
      {label != null && label.length > 0 && (
        <Text style={[styles.progressLabel, {color: palette.textTertiary}]}>{label}</Text>
      )}
    </View>
  );
}

export function EmptyState({
  icon,
  title,
  body,
  action,
}: {
  icon: string;
  title: string;
  body?: string;
  action?: React.ReactNode;
}): React.JSX.Element {
  const {palette, spacing, typography, radius} = useTheme();
  return (
    <View
      style={[
        styles.empty,
        {
          paddingVertical: spacing.xl,
          paddingHorizontal: spacing.lg,
          borderRadius: radius.lg,
          gap: spacing.sm + 2,
        },
      ]}>
      <View style={[styles.emptyIcon, {backgroundColor: palette.surfaceVariant, borderRadius: radius.full}]}>
        <Icon name={icon} size={22} color={palette.textTertiary} label={null} />
      </View>
      <Text style={[typography.itemTitle, {color: palette.text}]}>{title}</Text>
      {body != null && (
        <Text style={[typography.bodySmall, {color: palette.textSecondary, textAlign: 'center'}]}>
          {body}
        </Text>
      )}
      {action != null && <View style={{marginTop: spacing.sm + 4}}>{action}</View>}
    </View>
  );
}

export function LoadingState({message}: {message?: string}): React.JSX.Element {
  const {palette, spacing} = useTheme();
  return (
    <View style={[styles.loading, {gap: spacing.md, paddingVertical: spacing.xl}]}>
      <View style={[styles.spinner, {borderTopColor: palette.accent, borderRightColor: palette.border}]} />
      {message != null && (
        <Text style={{color: palette.textSecondary, textAlign: 'center'}}>{message}</Text>
      )}
    </View>
  );
}

const styles = StyleSheet.create({
  progressRail: {
    height: 6,
    width: '100%',
    overflow: 'hidden',
  },
  progressFill: {
    height: 6,
  },
  progressLabel: {
    fontSize: 12,
    marginTop: 6,
  },
  empty: {
    alignItems: 'center',
  },
  emptyIcon: {
    width: 48,
    height: 48,
    alignItems: 'center',
    justifyContent: 'center',
    marginBottom: 4,
  },
  loading: {
    alignItems: 'center',
  },
  spinner: {
    width: 28,
    height: 28,
    borderRadius: 14,
    borderWidth: 3,
    borderBottomColor: 'transparent',
    borderLeftColor: 'transparent',
  },
});
