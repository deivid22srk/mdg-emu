/**
 * Pastas: escolher pasta SAF, pastas recentes, remover, conceder acesso a
 * todos os arquivos. Espelha FoldersScreen.kt (SAF via módulo nativo).
 */
import React, {useEffect} from 'react';
import {BackHandler, Text, View} from 'react-native';
import {Button} from '../components/Button';
import {Card} from '../components/Card';
import {ListItem} from '../components/ListItem';
import {EmptyState} from '../components/Feedback';
import {Screen} from '../components/Screen';
import {SectionHeader} from '../components/Controls';
import {useTheme} from '../hooks/useTheme';
import {t} from '../hooks/useStrings';
import {useNavigation} from '../navigation/navigation';
import {MdgBridge} from '../native/MdgBridge';
import {useSnapshotOrDefault} from '../store/useMdgStore';

export function FoldersScreen(): React.JSX.Element {
  const {pop, navigateTop} = useNavigation();
  const {palette} = useTheme();
  const snapshot = useSnapshotOrDefault();
  const settings = snapshot.settings;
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

  const currentUri = settings.gameFolderUri;

  return (
    <Screen
      title={t('folders_title')}
      onBack={back}
      footer={
        <Button
          title={t('action_choose_folder')}
          icon="folder-plus"
          onPress={() => void MdgBridge.pickFolder(currentUri)}
        />
      }>
      <Text style={[subtitle, {color: palette.textSecondary}]}>{t('folders_subtitle')}</Text>

      <SectionHeader title={t('folders_current')} />
      <Card>
        <View style={{padding: 4}}>
          <ListItem
            title={currentUri != null ? t('folders_in_use') : t('folders_none')}
            subtitle={currentUri != null ? t('folders_root') : t('folders_howto_body')}
            icon="folder"
          />
        </View>
      </Card>

      {settings.recentFolders.length > 0 && (
        <>
          <SectionHeader title={t('folders_recent')} />
          <Card>
            <View style={{padding: 4}}>
              {settings.recentFolders.map(uri => (
                <ListItem
                  key={uri}
                  title={shortUri(uri)}
                  subtitle={uri === currentUri ? t('folders_in_use') : t('folders_use')}
                  onPress={() => void MdgBridge.onFolderChosen(uri)}
                />
              ))}
            </View>
          </Card>
        </>
      )}

      {settings.recentFolders.length === 0 && currentUri == null && (
        <EmptyState
          icon="folder"
          title={t('folders_none')}
          body={t('folders_howto_body')}
        />
      )}

      <SectionHeader title={t('folders_permission_title')} />
      <Card>
        <View style={{padding: 16, gap: 8}}>
          <Text style={[subtitle, {color: palette.textTertiary}]}>
            {t('folders_permission_body')}
          </Text>
          <Button
            title={t('folders_grant_access')}
            icon="shield"
            variant="tonal"
            onPress={() => void MdgBridge.grantAllFilesAccess()}
          />
        </View>
      </Card>
      <Text style={[subtitle, {color: palette.textTertiary}]}>
        {t('folders_howto_body')}
      </Text>
    </Screen>
  );
}

/** Mostra o fim do caminho do content URI (legível para o usuário). */
function shortUri(uri: string): string {
  const decoded = decodeURIComponent(uri);
  const parts = decoded.split(':');
  const last = parts[parts.length - 1];
  return last == null || last.length === 0 ? t('folders_unknown') : last;
}

const subtitle = {fontSize: 13, lineHeight: 18, paddingHorizontal: 16};
