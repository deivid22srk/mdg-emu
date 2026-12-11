/**
 * Tela de categoria de configurações: as 6 seções com todos os controles
 * existentes (tema, cor dinâmica, idioma, CPU, FPS, resolução, driver
 * Turnip, controles de toque, gamepad, pastas, sobre, restaurar padrões,
 * diagnóstico). Espelha SettingsCategoryScreen + seções de SettingsScreen.kt.
 */
import React, {useState} from 'react';
import {BackHandler, Text, View} from 'react-native';
import {useEffect} from 'react';
import {Card} from '../components/Card';
import {ListItem} from '../components/ListItem';
import {MdgDialog} from '../components/Dialog';
import {Screen} from '../components/Screen';
import {Segmented, SliderRow, SectionHeader} from '../components/Controls';
import {useTheme} from '../hooks/useTheme';
import {t} from '../hooks/useStrings';
import {useNavigation} from '../navigation/navigation';
import {MdgBridge} from '../native/MdgBridge';
import {useSnapshotOrDefault} from '../store/useMdgStore';
import {SETTINGS_CATEGORIES} from './SettingsScreen';
import type {ControlMode, CpuMode, ResolutionId, ThemeMode} from '../types/mdg';

export function SettingsCategoryScreen({segment}: {segment: string}): React.JSX.Element {
  const {pop, navigateTop} = useNavigation();
  const info = SETTINGS_CATEGORIES.find(category => category.segment === segment);
  const title = info != null ? t(info.titleKey) : t('settings_title');

  useEffect(() => {
    const subscription = BackHandler.addEventListener('hardwareBackPress', () => {
      if (!pop()) {
        navigateTop({name: 'settings'});
      }
      return true;
    });
    return () => subscription.remove();
  }, [pop, navigateTop]);

  return (
    <Screen title={title} onBack={() => (pop() ? undefined : navigateTop({name: 'settings'}))}>
      {segment === 'appearance' && <AppearanceSection />}
      {segment === 'performance' && <PerformanceSection />}
      {segment === 'video' && <VideoSection />}
      {segment === 'controls' && <ControlsSection />}
      {segment === 'system' && <SystemSection />}
      {segment === 'advanced' && <AdvancedSection />}
    </Screen>
  );
}

// --------------------------------------------------------------------------
// Aparência
// --------------------------------------------------------------------------

function AppearanceSection(): React.JSX.Element {
  const snapshot = useSnapshotOrDefault();
  const settings = snapshot.settings;
  return (
    <View>
      <SectionHeader title={t('settings_theme')} icon="sun" />
      <Card>
        <View style={{padding: 12}}>
          <Segmented<ThemeMode>
            options={[
              {value: 'system', label: t('settings_theme_system')},
              {value: 'light', label: t('settings_theme_light')},
              {value: 'dark', label: t('settings_theme_dark')},
              {value: 'amoled', label: t('settings_theme_amoled')},
            ]}
            selected={settings.themeMode}
            onSelect={mode => void MdgBridge.setThemeMode(mode)}
          />
        </View>
      </Card>
      <SectionHeader title={t('settings_dynamic_color')} />
      <Card>
        <View style={{padding: 4}}>
          <ListItem
            title={t('settings_dynamic_color')}
            subtitle={
              snapshot.device.accentHex == null
                ? t('settings_dynamic_color_unavailable')
                : t('settings_dynamic_color_summary')
            }
            switchValue={settings.dynamicColor && snapshot.device.accentHex != null}
            disabled={snapshot.device.accentHex == null}
            onSwitchChange={value => void MdgBridge.setDynamicColor(value)}
          />
        </View>
      </Card>
    </View>
  );
}

// --------------------------------------------------------------------------
// Performance
// --------------------------------------------------------------------------

function PerformanceSection(): React.JSX.Element {
  const snapshot = useSnapshotOrDefault();
  const {palette} = useTheme();
  const settings = snapshot.settings;
  const fpsOptions: Array<{value: number; label: string}> = [
    {value: 30, label: '30'},
    {value: 45, label: '45'},
    {value: 60, label: '60'},
    {value: 90, label: '90'},
    {value: 120, label: '120'},
    {value: 0, label: t('settings_fps_unlimited_short')},
  ];
  const fpsLabel =
    settings.fpsLimit === 0
      ? t('settings_fps_unlimited')
      : t('settings_fps_value').replace('%d', String(settings.fpsLimit));

  return (
    <View>
      <SectionHeader title={t('settings_cpu_mode')} icon="zap" />
      <Card>
        <View style={{padding: 12}}>
          <Segmented<CpuMode>
            options={[
              {value: 'jit', label: t('settings_cpu_jit')},
              {value: 'interpreter', label: t('settings_cpu_interp')},
            ]}
            selected={settings.cpuMode}
            onSelect={mode => void MdgBridge.setCpuMode(mode)}
          />
          <Text style={[subtitleStyle, {marginTop: 8, color: palette.textTertiary}]}>
            {t('settings_cpu_summary')}
          </Text>
        </View>
      </Card>

      <SectionHeader title={t('settings_fps_limit')} icon="zap" />
      <Card>
        <View style={{padding: 12}}>
          <Segmented<string>
            options={fpsOptions.map(option => ({
              value: String(option.value),
              label: option.label,
            }))}
            selected={String(settings.fpsLimit)}
            onSelect={value => void MdgBridge.setFpsLimit(Number(value))}
          />
          <Text style={[subtitleStyle, {marginTop: 8, color: palette.textTertiary}]}>{fpsLabel}</Text>
          <Text style={[subtitleStyle, {marginTop: 4, color: palette.textTertiary}]}>
            {t('settings_fps_note')}
          </Text>
        </View>
      </Card>
    </View>
  );
}

const subtitleStyle = {fontSize: 13, lineHeight: 18, paddingHorizontal: 16};

// --------------------------------------------------------------------------
// Vídeo
// --------------------------------------------------------------------------

function VideoSection(): React.JSX.Element {
  const snapshot = useSnapshotOrDefault();
  const {palette} = useTheme();
  const settings = snapshot.settings;
  return (
    <View>
      <SectionHeader title={t('settings_resolution')} icon="monitor" />
      <Card>
        <View style={{padding: 12}}>
          <Segmented<ResolutionId>
            options={[
              {value: 'native', label: t('settings_resolution_native')},
              {value: '720p', label: t('settings_resolution_720')},
              {value: '540p', label: t('settings_resolution_540')},
              {value: '480p', label: t('settings_resolution_480')},
            ]}
            selected={settings.resolution}
            onSelect={resolution => void MdgBridge.setResolution(resolution)}
          />
          <Text style={[subtitleStyle, {marginTop: 8}]}>{t('settings_resolution_note')}</Text>
        </View>
      </Card>

      <SectionHeader title={t('settings_driver')} />
      <Card>
        <View style={{padding: 4}}>
          <ListItem
            title={
              settings.customDriverName != null
                ? settings.customDriverName
                : t('settings_driver_system')
            }
            subtitle={t('settings_driver_summary')}
            icon="layers"
            onPress={() => void MdgBridge.pickDriverZip()}
          />
          {settings.customDriverPath != null && (
            <ListItem
              title={t('settings_driver_remove')}
              icon="trash-2"
              danger={true}
              onPress={() => void MdgBridge.clearCustomDriver()}
            />
          )}
        </View>
      </Card>
      <Text style={[subtitleStyle, {color: palette.textTertiary}]}>{t('settings_driver_note')}</Text>
      {snapshot.driverInstallError != null && (
        <Text style={[subtitleStyle, {color: palette.error}]}>
          {`${t('settings_driver_error')}: ${snapshot.driverInstallError}`}
        </Text>
      )}
    </View>
  );
}

// --------------------------------------------------------------------------
// Controles
// --------------------------------------------------------------------------

function ControlsSection(): React.JSX.Element {
  const {push} = useNavigation();
  const snapshot = useSnapshotOrDefault();
  const settings = snapshot.settings;
  return (
    <View>
      <SectionHeader title={t('settings_controls')} icon="gamepad" />
      <Card>
        <View style={{padding: 4}}>
          <ListItem
            title={t('settings_controls_enabled')}
            subtitle={t('settings_controls_enabled_summary')}
            switchValue={settings.touchControlsEnabled}
            onSwitchChange={value => void MdgBridge.setTouchControlsEnabled(value)}
          />
          <SliderRow
            title={t('settings_touch_opacity')}
            value={settings.touchOpacity}
            min={0.2}
            max={1}
            step={0.05}
            display={`${Math.round(settings.touchOpacity * 100)}%`}
            onChange={value => void MdgBridge.setTouchOpacity(value)}
          />
          <SliderRow
            title={t('settings_touch_scale')}
            value={settings.touchScale}
            min={0.6}
            max={1.8}
            step={0.1}
            display={`${settings.touchScale.toFixed(1)}x`}
            onChange={value => void MdgBridge.setTouchScale(value)}
          />
          <ListItem
            title={t('settings_left_handed')}
            subtitle={t('settings_left_handed_summary')}
            switchValue={settings.leftHanded}
            onSwitchChange={value => void MdgBridge.setLeftHanded(value)}
          />
          <ListItem
            title={t('settings_haptics')}
            subtitle={t('settings_haptics_summary')}
            switchValue={settings.haptics}
            onSwitchChange={value => void MdgBridge.setHaptics(value)}
          />
          <ListItem
            title={t('settings_analog_sticks')}
            subtitle={t('settings_analog_sticks_summary')}
            switchValue={settings.analogSticksEnabled}
            onSwitchChange={value => void MdgBridge.setAnalogSticksEnabled(value)}
          />
        </View>
      </Card>

      <SectionHeader title={t('drawer_control_mode')} />
      <Card>
        <View style={{padding: 12}}>
          <Segmented<ControlMode>
            options={[
              {value: 'gamepad', label: t('drawer_control_gamepad')},
              {value: 'keyboard', label: t('drawer_control_keyboard')},
              {value: 'keyboard_as_gamepad', label: t('drawer_control_keyboard_as_gamepad')},
            ]}
            selected={settings.controlMode}
            onSelect={mode => void MdgBridge.setControlMode(mode)}
          />
        </View>
      </Card>

      <SectionHeader title={t('drawer_stick_keys')} />
      <Card>
        <View style={{padding: 12}}>
          <Segmented<string>
            options={[
              {value: 'off', label: t('drawer_stick_off')},
              {value: 'wasd', label: t('drawer_stick_wasd')},
              {value: 'arrows', label: t('drawer_stick_arrows')},
            ]}
            selected={settings.leftStickKeys}
            onSelect={map => void MdgBridge.setLeftStickKeys(map as 'off' | 'wasd' | 'arrows')}
          />
          <Text style={[subtitleStyle, {marginTop: 8}]}>{t('drawer_stick_keys_summary')}</Text>
        </View>
      </Card>

      <Card style={{marginTop: 8}}>
        <View style={{padding: 4}}>
          <ListItem
            title={t('drawer_edit_gamepad')}
            icon="edit-3"
            onPress={() => push({name: 'controls'})}
          />
          <ListItem
            title={t('settings_gamepad')}
            subtitle={
              snapshot.device.nativeAvailable ? undefined : t('about_native_missing')
            }
          />
        </View>
      </Card>
    </View>
  );
}

// --------------------------------------------------------------------------
// Sistema
// --------------------------------------------------------------------------

function SystemSection(): React.JSX.Element {
  const {push} = useNavigation();
  const snapshot = useSnapshotOrDefault();
  const settings = snapshot.settings;
  const [showLanguage, setShowLanguage] = useState(false);

  return (
    <View>
      <SectionHeader title={t('settings_language')} icon="globe" />
      <Card>
        <View style={{padding: 4}}>
          <ListItem
            title={t('settings_language')}
            subtitle={
              settings.languageTag == null
                ? t('settings_language_system')
                : settings.languageTag
            }
            onPress={() => setShowLanguage(true)}
          />
        </View>
      </Card>

      <SectionHeader title={t('nav_folders')} />
      <Card>
        <View style={{padding: 4}}>
          <ListItem
            title={t('folders_title')}
            subtitle={t('folders_subtitle')}
            icon="folder"
            onPress={() => push({name: 'folders'})}
          />
          <ListItem
            title={t('about_title')}
            subtitle={t('about_subtitle')}
            icon="info"
            onPress={() => push({name: 'about'})}
          />
        </View>
      </Card>

      <MdgDialog
        visible={showLanguage}
        title={t('settings_language')}
        onDismiss={() => setShowLanguage(false)}
        actions={[
          {title: t('action_close'), onPress: () => setShowLanguage(false)},
        ]}>
        <View>
          <ListItem
            title={t('settings_language_system')}
            onPress={() => {
              void MdgBridge.setLanguageTag(null);
              setShowLanguage(false);
            }}
            value={settings.languageTag == null ? '✓' : undefined}
          />
          <ListItem
            title="Português (Brasil)"
            onPress={() => {
              void MdgBridge.setLanguageTag('pt-BR');
              setShowLanguage(false);
            }}
            value={settings.languageTag === 'pt-BR' ? '✓' : undefined}
          />
          <ListItem
            title="English"
            onPress={() => {
              void MdgBridge.setLanguageTag('en');
              setShowLanguage(false);
            }}
            value={settings.languageTag === 'en' ? '✓' : undefined}
          />
        </View>
      </MdgDialog>
    </View>
  );
}

// --------------------------------------------------------------------------
// Avançado
// --------------------------------------------------------------------------

function AdvancedSection(): React.JSX.Element {
  const {push} = useNavigation();
  const {palette} = useTheme();
  const [showReset, setShowReset] = useState(false);
  return (
    <View>
      <SectionHeader title={t('settings_advanced')} icon="terminal" />
      <Card>
        <View style={{padding: 4}}>
          <ListItem
            title={t('settings_restore_defaults')}
            subtitle={t('settings_restore_summary')}
            icon="rotate-cw"
            onPress={() => setShowReset(true)}
          />
          <ListItem
            title={t('about_logs')}
            subtitle={t('about_logs_summary')}
            icon="terminal"
            onPress={() => push({name: 'about'})}
          />
          <ListItem
            title={t('settings_diagnostic')}
            subtitle={t('settings_diagnostic_summary')}
            icon="shield"
            onPress={() => push({name: 'about'})}
          />
        </View>
      </Card>
      <Text style={[subtitleStyle, {color: palette.textTertiary}]}>{t('settings_apply_restart_hint')}</Text>

      <MdgDialog
        visible={showReset}
        title={t('settings_restore_confirm_title')}
        body={t('settings_restore_confirm_body')}
        onDismiss={() => setShowReset(false)}
        actions={[
          {
            title: t('action_reset'),
            variant: 'danger',
            onPress: () => {
              void MdgBridge.resetBehaviorToDefaults();
              setShowReset(false);
            },
          },
          {title: t('action_cancel'), onPress: () => setShowReset(false)},
        ]}
      />
    </View>
  );
}
