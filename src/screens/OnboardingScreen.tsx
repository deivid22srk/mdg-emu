/**
 * Onboarding: boas-vindas → pasta (SAF) → tema → concluir. Espelha
 * OnboardingScreen.kt (3 passos, mesmos textos do resources).
 */
import React, {useState} from 'react';
import {StyleSheet, Text, View} from 'react-native';
import {Button} from '../components/Button';
import {AppLogo} from '../components/AppLogo';
import {ListItem} from '../components/ListItem';
import {Card} from '../components/Card';
import {Segmented} from '../components/Controls';
import {Icon} from '../components/Icon';
import {useTheme} from '../hooks/useTheme';
import {t} from '../hooks/useStrings';
import {MdgBridge} from '../native/MdgBridge';
import {useSnapshotOrDefault} from '../store/useMdgStore';
import type {ThemeMode} from '../types/mdg';

export function OnboardingScreen(): React.JSX.Element {
  const {palette, spacing, radius, typography} = useTheme();
  const snapshot = useSnapshotOrDefault();
  const [step, setStep] = useState(0);

  const folderUri = snapshot.settings.gameFolderUri;
  const totalSteps = 3;

  const next = (): void => setStep(previous => Math.min(previous + 1, totalSteps - 1));
  const back = (): void => setStep(previous => Math.max(previous - 1, 0));

  return (
    <View
      style={[
        styles.root,
        {
          backgroundColor: palette.background,
          paddingTop: snapshot.insets.top + spacing.xl,
          paddingHorizontal: spacing.lg,
          paddingBottom: snapshot.insets.bottom + spacing.lg,
        },
      ]}>
      <View style={styles.flex}>
        {step === 0 && (
          <View style={{gap: spacing.lg, alignItems: 'center'}}>
            <AppLogo size={64} />
            <Text style={[typography.display, {color: palette.text, textAlign: 'center'}]}>
              {t('onboarding_welcome_title')}
            </Text>
            <Text style={[typography.body, {color: palette.textSecondary, textAlign: 'center'}]}>
              {t('onboarding_welcome_body')}
            </Text>
            <Card style={{alignSelf: 'stretch'}}>
              <View style={{padding: 4}}>
                <FeatureRow icon="folder" title={t('onboarding_feature_library')} body={t('onboarding_feature_library_body')} />
                <FeatureRow icon="gamepad" title={t('onboarding_feature_expressive')} body={t('onboarding_feature_expressive_body')} />
                <FeatureRow icon="zap" title={t('onboarding_feature_real')} body={t('onboarding_feature_real_body')} />
              </View>
            </Card>
          </View>
        )}

        {step === 1 && (
          <View style={{gap: spacing.lg}}>
            <Text style={[typography.display, {color: palette.text}]}>
              {t('onboarding_folder_title')}
            </Text>
            <Text style={[typography.body, {color: palette.textSecondary}]}>
              {t('onboarding_folder_body')}
            </Text>
            <Card>
              <View style={{padding: 4}}>
                <ListItem
                  title={
                    folderUri != null
                      ? t('onboarding_folder_selected_label')
                      : t('onboarding_no_folder')
                  }
                  subtitle={folderUri != null ? shortUri(folderUri) : t('onboarding_folder_hint')}
                  icon="folder"
                  onPress={() => void MdgBridge.pickFolder(folderUri)}
                />
              </View>
            </Card>
            <Button
              title={t('onboarding_permission_all_files')}
              icon="shield"
              variant="tonal"
              onPress={() => void MdgBridge.grantAllFilesAccess()}
            />
            <Text style={[typography.bodySmall, {color: palette.textTertiary}]}>
              {t('onboarding_folder_hint')}
            </Text>
          </View>
        )}

        {step === 2 && (
          <View style={{gap: spacing.lg}}>
            <Text style={[typography.display, {color: palette.text}]}>
              {t('onboarding_theme_title')}
            </Text>
            <Text style={[typography.body, {color: palette.textSecondary}]}>
              {t('onboarding_theme_body')}
            </Text>
            <Card>
              <View style={{padding: 12}}>
                <Segmented<ThemeMode>
                  options={[
                    {value: 'system', label: t('settings_theme_system')},
                    {value: 'light', label: t('settings_theme_light')},
                    {value: 'dark', label: t('settings_theme_dark')},
                    {value: 'amoled', label: t('settings_theme_amoled')},
                  ]}
                  selected={snapshot.settings.themeMode}
                  onSelect={mode => void MdgBridge.setThemeMode(mode)}
                />
              </View>
            </Card>
            <Text style={[typography.bodySmall, {color: palette.textTertiary}]}>
              {t('onboarding_theme_footer')}
            </Text>
          </View>
        )}
      </View>

      <View style={[styles.nav, {gap: spacing.sm + 4, paddingTop: spacing.lg}]}>
        <View style={[styles.dots, {gap: 6}]}>
          {[0, 1, 2].map(index => (
            <View
              key={index}
              style={[
                styles.dot,
                {
                  borderRadius: radius.full,
                  backgroundColor: index === step ? palette.accent : palette.border,
                },
              ]}
            />
          ))}
        </View>
        <View style={{flexDirection: 'row', gap: spacing.sm + 4, flexWrap: 'wrap'}}>
          {step > 0 && (
            <Button title={t('action_back')} variant="ghost" onPress={back} />
          )}
          {step < totalSteps - 1 ? (
            <Button
              title={step === 0 ? t('action_continue') : t('action_skip')}
              variant={step === 0 ? 'primary' : 'tonal'}
              onPress={next}
            />
          ) : (
            <Button
              title={t('onboarding_finish')}
              icon="check"
              onPress={() => void MdgBridge.setOnboardingDone(true)}
            />
          )}
        </View>
      </View>
    </View>
  );
}

function FeatureRow({
  icon,
  title,
  body,
}: {
  icon: 'folder' | 'gamepad' | 'zap';
  title: string;
  body: string;
}): React.JSX.Element {
  const {palette, spacing, typography} = useTheme();
  return (
    <View style={{flexDirection: 'row', gap: spacing.md, padding: 10, alignItems: 'flex-start'}}>
      <View style={{paddingTop: 2}}>
        <Icon name={icon} size={18} color={palette.accent} label={null} />
      </View>
      <View style={{flex: 1}}>
        <Text style={[typography.itemTitle, {color: palette.text}]}>{title}</Text>
        <Text style={[typography.bodySmall, {color: palette.textSecondary, marginTop: 2}]}>
          {body}
        </Text>
      </View>
    </View>
  );
}

function shortUri(uri: string): string {
  const decoded = decodeURIComponent(uri);
  const parts = decoded.split(':');
  return parts[parts.length - 1] ?? t('folders_unknown');
}

const styles = StyleSheet.create({
  root: {
    flex: 1,
  },
  flex: {
    flex: 1,
    justifyContent: 'center',
  },
  nav: {
    flexDirection: 'row',
    alignItems: 'center',
    justifyContent: 'space-between',
    flexWrap: 'wrap',
  },
  dots: {
    flexDirection: 'row',
  },
  dot: {
    width: 8,
    height: 8,
  },
});
