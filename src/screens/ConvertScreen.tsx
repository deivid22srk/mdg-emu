/**
 * Conversão CUE/BIN → ISO: nome do jogo, capa da galeria, progresso,
 * cancelamento e resultado. Espelha ConvertScreen.kt consumindo o estado
 * `convert` do snapshot (o fluxo é controlado pelo AppViewModel nativo).
 */
import React, {useEffect} from 'react';
import {BackHandler, Image, Text, View} from 'react-native';
import {Button} from '../components/Button';
import {Card} from '../components/Card';
import {ListItem} from '../components/ListItem';
import {EmptyState, ProgressBar} from '../components/Feedback';
import {Screen} from '../components/Screen';
import {useTheme} from '../hooks/useTheme';
import {t} from '../hooks/useStrings';
import {useNavigation} from '../navigation/navigation';
import {MdgBridge} from '../native/MdgBridge';
import {useSnapshotOrDefault} from '../store/useMdgStore';
import {formatBytes, progressRatio} from '../utils/format';

export function ConvertScreen(): React.JSX.Element {
  const {pop, navigateTop} = useNavigation();
  const {palette, spacing, radius, typography} = useTheme();
  const snapshot = useSnapshotOrDefault();
  const convert = snapshot.convert;
  const library = snapshot.library;
  const back = (): void => {
    if (!pop()) {
      navigateTop({name: 'library'});
    }
  };

  useEffect(() => {
    const subscription = BackHandler.addEventListener('hardwareBackPress', () => {
      back();
      return true;
    });
    return () => subscription.remove();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const goBackToLibrary = (): void => {
    void MdgBridge.dismissConvertState();
    navigateTop({name: 'library'});
  };

  let body: React.ReactNode;
  if (convert.kind === 'idle') {
    // Sem conversão ativa: lista os candidatos da biblioteca.
    const installables = library.kind === 'ready' ? library.installables : [];
    const convertible = installables.filter(item => item.kind !== 'zip');
    body = convertible.length === 0 ? (
      <EmptyState
        icon="disc"
        title={t('convert_title')}
        body={t('library_empty_body')}
        action={
          <Button title={t('action_back')} variant="tonal" onPress={back} />
        }
      />
    ) : (
      <Card>
        <View style={{padding: 4}}>
          {convertible.map(item => (
            <ListItem
              key={item.relativePath}
              icon="disc"
              title={item.name}
              subtitle={`${t(item.kind === 'bin_cue' ? 'install_kind_cd' : 'install_kind_iso')} · ${formatBytes(item.sizeBytes)}`}
              onPress={() => void MdgBridge.requestConvert(item.relativePath)}
            />
          ))}
        </View>
      </Card>
    );
  } else if (convert.kind === 'editing') {
    body = (
      <Card>
        <View style={{padding: 16, gap: spacing.md}}>
          <Text style={[typography.bodySmall, {color: palette.textTertiary}]}>
            {`${t('convert_source_detected')}: ${convert.item.relativePath}`}
          </Text>

          <Text style={[typography.itemTitle, {color: palette.text}]}>
            {t('convert_name_label')}
          </Text>
          <NameField
            value={convert.gameName}
            onChange={name => void MdgBridge.setConvertName(name)}
          />

          <Text style={[typography.itemTitle, {color: palette.text}]}>
            {t('convert_cover_label')}
          </Text>
          <View style={{flexDirection: 'row', gap: spacing.md, alignItems: 'center'}}>
            {convert.coverUri != null && (
              <Image
                source={{uri: convert.coverUri}}
                style={{width: 72, height: 100, borderRadius: radius.sm}}
                resizeMode="cover"
                accessibilityLabel={t('convert_cover_label')}
              />
            )}
            <View style={{gap: spacing.sm + 2}}>
              <Button
                title={t('convert_cover_choose')}
                icon="image"
                variant="tonal"
                compact={true}
                loading={convert.resizing}
                onPress={() => void MdgBridge.pickCoverImage()}
              />
              {convert.coverUri != null && (
                <Button
                  title={t('convert_cover_remove')}
                  variant="ghost"
                  compact={true}
                  onPress={() => void MdgBridge.setConvertCover(null)}
                />
              )}
            </View>
          </View>
          <Text style={[typography.bodySmall, {color: palette.textTertiary}]}>
            {t('convert_cover_hint')}
          </Text>
          {convert.error != null && (
            <Text style={[typography.bodySmall, {color: palette.error}]}>{convert.error}</Text>
          )}
          <View style={{flexDirection: 'row', gap: spacing.sm + 4, flexWrap: 'wrap'}}>
            <Button
              title={t('convert_button')}
              icon="disc"
              disabled={convert.gameName.trim().length === 0 || convert.resizing}
              onPress={() => void MdgBridge.confirmConvert()}
            />
            <Button title={t('action_cancel')} variant="ghost" onPress={back} />
          </View>
        </View>
      </Card>
    );
  } else if (convert.kind === 'running') {
    const ratio = progressRatio(convert.progress.writtenBytes, convert.progress.totalBytes);
    body = (
      <Card>
        <View style={{padding: 16, gap: spacing.md}}>
          <Text style={[typography.itemTitle, {color: palette.text}]}>
            {t('convert_running_title')}
          </Text>
          <ProgressBar
            ratio={ratio}
            label={`${formatBytes(convert.progress.writtenBytes)} / ${formatBytes(convert.progress.totalBytes)}`}
          />
          <Button
            title={t('action_cancel')}
            variant="danger"
            onPress={() => void MdgBridge.cancelConvert()}
          />
        </View>
      </Card>
    );
  } else if (convert.kind === 'done') {
    body = (
      <Card>
        <View style={{padding: 16, gap: spacing.md}}>
          <Text style={[typography.itemTitle, {color: palette.text}]}>
            {`${t('convert_done')}: ${convert.outputName}`}
          </Text>
          <Button title={t('action_back')} onPress={goBackToLibrary} />
        </View>
      </Card>
    );
  } else {
    body = (
      <Card>
        <View style={{padding: 16, gap: spacing.md}}>
          <Text style={[typography.itemTitle, {color: palette.error}]}>
            {t('convert_failed_title')}
          </Text>
          <Text style={[typography.bodySmall, {color: palette.textSecondary}]}>
            {convert.message}
          </Text>
          <Button title={t('action_back')} variant="tonal" onPress={goBackToLibrary} />
        </View>
      </Card>
    );
  }

  return (
    <Screen title={t('convert_title')} onBack={back}>
      {body}
    </Screen>
  );
}

import {TextInput} from 'react-native';

function NameField({
  value,
  onChange,
}: {
  value: string;
  onChange: (text: string) => void;
}): React.JSX.Element {
  const {palette, radius, typography} = useTheme();
  return (
    <TextInput
      value={value}
      onChangeText={onChange}
      placeholder={t('convert_name_hint')}
      placeholderTextColor={palette.textTertiary}
      style={[
        styles.input,
        {
          color: palette.text,
          backgroundColor: palette.surfaceVariant,
          borderColor: palette.border,
          borderRadius: radius.md,
          ...typography.body,
        },
      ]}
      accessibilityLabel={t('convert_name_label')}
    />
  );
}

const styles = {
  input: {
    borderWidth: 1,
    minHeight: 48,
    paddingHorizontal: 14,
  },
};
