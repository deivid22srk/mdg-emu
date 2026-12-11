/**
 * Sobre: versão, núcleo nativo, capacidades GPU/JIT/present, logs e créditos.
 * Espelha AboutScreen.kt (os diagnósticos vêm do módulo nativo).
 */
import React, {useEffect, useState} from 'react';
import {BackHandler, ScrollView, Text, View} from 'react-native';
import {Card, CardHeader} from '../components/Card';
import {ListItem} from '../components/ListItem';
import {Screen} from '../components/Screen';
import {useTheme} from '../hooks/useTheme';
import {t} from '../hooks/useStrings';
import {useNavigation} from '../navigation/navigation';
import {MdgBridge} from '../native/MdgBridge';
import {useSnapshotOrDefault} from '../store/useMdgStore';
import type {NativeDiagnostics} from '../types/mdg';

export function AboutScreen(): React.JSX.Element {
  const {pop} = useNavigation();
  const {palette, radius, spacing, typography} = useTheme();
  const snapshot = useSnapshotOrDefault();
  const [diagnostics, setDiagnostics] = useState<NativeDiagnostics | null>(null);

  useEffect(() => {
    const subscription = BackHandler.addEventListener('hardwareBackPress', () => {
      pop();
      return true;
    });
    void MdgBridge.getDiagnostics()
      .then(setDiagnostics)
      .catch(() => setDiagnostics(null));
    return () => subscription.remove();
  }, [pop]);

  const nativeAvailable = snapshot.device.nativeAvailable;

  return (
    <Screen title={t('about_title')} onBack={pop}>
      <View style={{flexDirection: 'row', alignItems: 'center', gap: spacing.md, paddingTop: 4}}>
        <View style={{width: 44, height: 44, borderRadius: radius.md, backgroundColor: palette.accent, alignItems: 'center', justifyContent: 'center'}}>
          <Text style={{color: palette.onAccent, fontWeight: '700', fontSize: 18}}>M</Text>
        </View>
        <View>
          <Text style={[typography.title, {color: palette.text}]}>{t('app_name')}</Text>
          <Text style={[typography.bodySmall, {color: palette.textTertiary}]}>
            {t('app_tagline')}
          </Text>
        </View>
      </View>

      <Card style={{marginTop: spacing.md + 2}}>
        <CardHeader icon="info" title={t('about_build')} />
        <View style={{padding: 4}}>
          <ListItem title={t('about_version')} value={snapshot.device.appVersion} />
          <ListItem
            title={t('about_native')}
            subtitle={nativeAvailable ? t('about_native_summary') : t('about_native_missing')}
            value={nativeAvailable ? '✓' : undefined}
          />
          <ListItem title={t('about_device')} value={`Android · ${snapshot.device.locale}`} />
        </View>
      </Card>

      <Card style={{marginTop: spacing.md}}>
        <CardHeader icon="shield" title={t('about_core_caps')} />
        <View style={{padding: 4}}>
          <DiagnosticRow label="Vulkan" value={diagnostics?.gpuStatus ?? ''} />
          <DiagnosticRow label="JIT" value={diagnostics?.jitStatus ?? ''} />
          <DiagnosticRow label="Present" value={diagnostics?.presentStatus ?? ''} />
          <DiagnosticRow label={t('settings_cpu_effective')} value={diagnostics?.version ?? ''} />
        </View>
      </Card>

      <Card style={{marginTop: spacing.md}}>
        <CardHeader icon="terminal" title={t('about_logs')} trailing={t('about_logs_summary')} />
        <View style={{padding: 4}}>
          {snapshot.logs.length === 0 ? (
            <Text style={[typography.bodySmall, {color: palette.textTertiary, padding: 12}]}>
              {t('about_logs_empty')}
            </Text>
          ) : (
            <ScrollView
              horizontal={false}
              style={{maxHeight: 220}}
              nestedScrollEnabled={true}>
              {snapshot.logs.slice(-40).map((line, index) => (
                <Text
                  key={`${line.time}-${index}`}
                  style={[typography.bodySmall, {color: palette.textSecondary, fontFamily: undefined}]}>
                  {`[${line.tag}] ${line.message}`}
                </Text>
              ))}
            </ScrollView>
          )}
        </View>
      </Card>

      <Card style={{marginTop: spacing.md, marginBottom: spacing.lg}}>
        <CardHeader icon="globe" title={t('about_source')} />
        <View style={{padding: 16, gap: 6}}>
          <Text style={[typography.bodySmall, {color: palette.textTertiary}]}>
            {t('about_source_body')}
          </Text>
          <Text style={[typography.bodySmall, {color: palette.textTertiary}]}>
            {t('about_licenses_body')}
          </Text>
          <Text style={[typography.bodySmall, {color: palette.textTertiary}]}>
            {t('about_privacy_body')}
          </Text>
        </View>
      </Card>
    </Screen>
  );
}

function DiagnosticRow({label, value}: {label: string; value: string}): React.JSX.Element {
  const display = value == null || value.length === 0 ? '—' : value;
  return (
    <ListItem title={label} value={display.length > 32 ? `${display.slice(0, 32)}…` : display} />
  );
}
