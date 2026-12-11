/**
 * Configurações: lista das 6 categorias (Aparência, Performance, Vídeo,
 * Controles, Sistema, Avançado) + diagnóstico. Espelha SettingsScreen.kt.
 */
import React from 'react';
import {BackHandler, StyleSheet, Text, View} from 'react-native';
import {useEffect} from 'react';
import {Card} from '../components/Card';
import {ListItem} from '../components/ListItem';
import {Screen} from '../components/Screen';
import {useTheme} from '../hooks/useTheme';
import {t} from '../hooks/useStrings';
import {useNavigation} from '../navigation/navigation';
import {useSnapshotOrDefault} from '../store/useMdgStore';

export interface SettingsCategoryInfo {
  readonly segment: string;
  readonly titleKey: string;
  readonly summaryKey: string;
  readonly icon: 'sun' | 'zap' | 'monitor' | 'gamepad' | 'shield' | 'terminal';
}

export const SETTINGS_CATEGORIES: readonly SettingsCategoryInfo[] = [
  {
    segment: 'appearance',
    titleKey: 'settings_appearance',
    summaryKey: 'settings_appearance_summary',
    icon: 'sun',
  },
  {
    segment: 'performance',
    titleKey: 'settings_performance',
    summaryKey: 'settings_performance_summary',
    icon: 'zap',
  },
  {
    segment: 'video',
    titleKey: 'settings_video',
    summaryKey: 'settings_video_summary',
    icon: 'monitor',
  },
  {
    segment: 'controls',
    titleKey: 'settings_controls',
    summaryKey: 'settings_controls_summary',
    icon: 'gamepad',
  },
  {
    segment: 'system',
    titleKey: 'settings_system',
    summaryKey: 'settings_system_summary',
    icon: 'shield',
  },
  {
    segment: 'advanced',
    titleKey: 'settings_advanced',
    summaryKey: 'settings_advanced_summary',
    icon: 'terminal',
  },
];

export function SettingsScreen(): React.JSX.Element {
  const {palette, spacing, radius, typography} = useTheme();
  const {push, navigateTop} = useNavigation();
  const snapshot = useSnapshotOrDefault();

  useEffect(() => {
    const subscription = BackHandler.addEventListener('hardwareBackPress', () => {
      if (snapshot.settings.onboardingDone) {
        // Em telas largas o rail continua visível: volta à biblioteca.
        navigateTop({name: 'library'});
        return true;
      }
      return false;
    });
    return () => subscription.remove();
  }, [navigateTop, snapshot.settings.onboardingDone]);

  return (
    <Screen title={t('settings_title')}>
      <Text style={[typography.body, {color: palette.textSecondary, marginTop: 4}]}>
        {t('settings_subtitle')}
      </Text>
      <Card style={{marginTop: spacing.md + 2}}>
        <View style={{padding: 4}}>
          {SETTINGS_CATEGORIES.map(category => (
            <ListItem
              key={category.segment}
              icon={category.icon}
              title={t(category.titleKey)}
              subtitle={t(category.summaryKey)}
              onPress={() => push({name: 'settingsCategory', segment: category.segment})}
            />
          ))}
        </View>
      </Card>
      <View style={[styles.footerNote, {borderRadius: radius.md, marginTop: spacing.md}]}>
        <Text style={[typography.bodySmall, {color: palette.textTertiary}]}>
          {t('about_version')} · MDG Emu
        </Text>
      </View>
    </Screen>
  );
}

const styles = StyleSheet.create({
  footerNote: {
    padding: 12,
    borderWidth: 1,
    borderColor: 'transparent',
    alignItems: 'center',
  },
});
