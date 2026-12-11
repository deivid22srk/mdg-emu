/**
 * Configurações por jogo: overrides de CPU, FPS, resolução, escala do touch
 * e argumentos de linha de comando. Espelha GameSettingsScreen.kt +
 * GameOverrideSections.kt. O jogo-alvo é o `selectedGame` do snapshot.
 */
import React, {useEffect, useState} from 'react';
import {BackHandler, StyleSheet, Text, TextInput, View} from 'react-native';
import {Button} from '../components/Button';
import {Card} from '../components/Card';
import {ListItem} from '../components/ListItem';
import {MdgDialog} from '../components/Dialog';
import {Screen} from '../components/Screen';
import {Segmented, SectionHeader, SliderRow} from '../components/Controls';
import {useTheme} from '../hooks/useTheme';
import {t} from '../hooks/useStrings';
import {useNavigation} from '../navigation/navigation';
import {MdgBridge} from '../native/MdgBridge';
import {useSnapshotOrDefault} from '../store/useMdgStore';
import type {CpuMode, ResolutionId} from '../types/mdg';

export function GameSettingsScreen(): React.JSX.Element {
  const {pop} = useNavigation();
  const {palette} = useTheme();
  const snapshot = useSnapshotOrDefault();
  const game = snapshot.selectedGame;
  const override = game != null ? snapshot.settings.gameOverrides[game.key] : undefined;
  const [cmdline, setCmdline] = useState(override?.cmdlineArgs ?? '');
  const [showCmdline, setShowCmdline] = useState(false);

  useEffect(() => {
    const subscription = BackHandler.addEventListener('hardwareBackPress', () => {
      pop();
      return true;
    });
    return () => subscription.remove();
  }, [pop]);

  if (game == null) {
    return (
      <Screen title={t('game_settings_title')} onBack={pop}>
        <Text style={{color: palette.textSecondary}}>{t('game_settings_subtitle')}</Text>
      </Screen>
    );
  }

  const hasOverride =
    override != null &&
    (override.cpuMode != null ||
      override.fpsLimit != null ||
      override.resolution != null ||
      override.touchScale != null ||
      (override.cmdlineArgs != null && override.cmdlineArgs.length > 0));

  return (
    <Screen
      title={t('game_settings_title')}
      onBack={pop}
      headerTrailing={
        hasOverride ? (
          <Button
            title={t('game_settings_reset')}
            variant="ghost"
            compact={true}
            onPress={() => void MdgBridge.clearGameOverride(game.key)}
          />
        ) : undefined
      }>
      <Text style={[subtitle, {color: palette.textSecondary}]}>{game.name}</Text>

      <SectionHeader title={t('settings_cpu_mode')} icon="zap" />
      <Card>
        <View style={{padding: 12, gap: 8}}>
          <Segmented<CpuMode | 'inherit'>
            options={[
              {value: 'jit', label: t('settings_cpu_jit')},
              {value: 'interpreter', label: t('settings_cpu_interp')},
              {value: 'inherit', label: t('game_global')},
            ]}
            selected={override?.cpuMode ?? 'inherit'}
            onSelect={value =>
              void MdgBridge.setGameOverride(game.key, {
                cpuMode: value === 'inherit' ? null : value,
                fpsLimit: override?.fpsLimit ?? null,
                resolution: override?.resolution ?? null,
                touchScale: override?.touchScale ?? null,
                cmdlineArgs: override?.cmdlineArgs ?? null,
              })
            }
          />
          <Text style={[subtitle, {color: palette.textTertiary}]}>
            {t('game_settings_effective')}
          </Text>
        </View>
      </Card>

      <SectionHeader title={t('settings_fps_limit')} />
      <Card>
        <View style={{padding: 12, gap: 8}}>
          <Segmented<string>
            options={[
              {value: '30', label: '30'},
              {value: '45', label: '45'},
              {value: '60', label: '60'},
              {value: '90', label: '90'},
              {value: '120', label: '120'},
              {value: '0', label: t('settings_fps_unlimited_short')},
              {value: 'inherit', label: t('game_global')},
            ]}
            selected={override?.fpsLimit != null ? String(override.fpsLimit) : 'inherit'}
            onSelect={value =>
              void MdgBridge.setGameOverride(game.key, {
                cpuMode: override?.cpuMode ?? null,
                fpsLimit: value === 'inherit' ? null : Number(value),
                resolution: override?.resolution ?? null,
                touchScale: override?.touchScale ?? null,
                cmdlineArgs: override?.cmdlineArgs ?? null,
              })
            }
          />
        </View>
      </Card>

      <SectionHeader title={t('settings_resolution')} />
      <Card>
        <View style={{padding: 12}}>
          <Segmented<ResolutionId | 'inherit'>
            options={[
              {value: 'native', label: t('settings_resolution_native')},
              {value: '720p', label: '720p'},
              {value: '540p', label: '540p'},
              {value: '480p', label: '480p'},
              {value: 'inherit', label: t('game_global')},
            ]}
            selected={override?.resolution ?? 'inherit'}
            onSelect={value =>
              void MdgBridge.setGameOverride(game.key, {
                cpuMode: override?.cpuMode ?? null,
                fpsLimit: override?.fpsLimit ?? null,
                resolution: value === 'inherit' ? null : value,
                touchScale: override?.touchScale ?? null,
                cmdlineArgs: override?.cmdlineArgs ?? null,
              })
            }
          />
        </View>
      </Card>

      <SectionHeader title={t('game_settings_override_touch')} />
      <Card>
        <SliderRow
          title={t('settings_touch_scale')}
          value={override?.touchScale ?? snapshot.settings.touchScale}
          min={0.6}
          max={1.8}
          step={0.1}
          display={`${(override?.touchScale ?? snapshot.settings.touchScale).toFixed(1)}x`}
          onChange={value =>
            void MdgBridge.setGameOverride(game.key, {
              cpuMode: override?.cpuMode ?? null,
              fpsLimit: override?.fpsLimit ?? null,
              resolution: override?.resolution ?? null,
              touchScale: value,
              cmdlineArgs: override?.cmdlineArgs ?? null,
            })
          }
        />
      </Card>
      <Text style={[subtitle, {color: palette.textTertiary}]}>
        {t('game_settings_override_touch_summary')}
      </Text>

      <SectionHeader title={t('game_settings_cmdline')} />
      <Card>
        <View style={{padding: 12, gap: 8}}>
          <Button
            title={
              (override?.cmdlineArgs ?? '').length > 0
                ? `${t('game_settings_cmdline_label')}: ${override?.cmdlineArgs ?? ''}`
                : t('game_settings_cmdline_label')
            }
            icon="terminal"
            variant="tonal"
            onPress={() => {
              setCmdline(override?.cmdlineArgs ?? '');
              setShowCmdline(true);
            }}
          />
          <Text style={[subtitle, {color: palette.textTertiary}]}>
            {t('game_settings_cmdline_summary')}
          </Text>
          <Text style={[subtitle, {color: palette.textTertiary}]}>
            {t('game_settings_cmdline_hint')}
          </Text>
        </View>
      </Card>
      <MdgDialog
        visible={showCmdline}
        title={t('game_settings_cmdline_label')}
        onDismiss={() => setShowCmdline(false)}
        actions={[
          {
            title: t('action_done'),
            onPress: () => {
              void MdgBridge.setGameOverride(game.key, {
                cpuMode: override?.cpuMode ?? null,
                fpsLimit: override?.fpsLimit ?? null,
                resolution: override?.resolution ?? null,
                touchScale: override?.touchScale ?? null,
                cmdlineArgs: cmdline.trim().length > 0 ? cmdline.trim() : null,
              });
              setShowCmdline(false);
            },
          },
          {title: t('action_cancel'), onPress: () => setShowCmdline(false)},
        ]}>
        <CmdlineInput value={cmdline} onChange={setCmdline} />
      </MdgDialog>

      <SectionHeader title={t('details_file')} />
      <Card>
        <View style={{padding: 4}}>
          {game.allExecutables.map(exe => (
            <ListItem
              key={exe}
              title={exe}
              onPress={() => void MdgBridge.setGameExecutable(game.key, exe)}
              value={exe === game.relativeExe ? '✓' : undefined}
            />
          ))}
        </View>
      </Card>
    </Screen>
  );
}

const subtitle = {fontSize: 13, lineHeight: 18, paddingHorizontal: 16};

const styles = StyleSheet.create({
  cmdlineInput: {
    borderWidth: 1,
    minHeight: 48,
    paddingHorizontal: 14,
    fontSize: 15,
  },
});

/** Campo de texto dos argumentos de linha de comando (estilizado com o tema). */
function CmdlineInput({
  value,
  onChange,
}: {
  value: string;
  onChange: (text: string) => void;
}): React.JSX.Element {
  const {palette, radius} = useTheme();
  return (
    <TextInput
      value={value}
      onChangeText={onChange}
      placeholder="-C2"
      placeholderTextColor={palette.textTertiary}
      autoCapitalize="none"
      autoCorrect={false}
      style={[
        styles.cmdlineInput,
        {
          color: palette.text,
          backgroundColor: palette.surfaceVariant,
          borderColor: palette.border,
          borderRadius: radius.md,
        },
      ]}
      accessibilityLabel={t('game_settings_cmdline_label')}
    />
  );
}
