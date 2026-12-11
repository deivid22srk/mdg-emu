/**
 * Saves: visão de salvamentos — hoje o núcleo ainda não grava save states
 * pelo app (SavesScreen.kt mostra o estado atual). Mantém a paridade.
 */
import React, {useEffect, useState} from 'react';
import {BackHandler, Text, View} from 'react-native';
import {Card} from '../components/Card';
import {ListItem} from '../components/ListItem';
import {EmptyState} from '../components/Feedback';
import {Screen} from '../components/Screen';
import {useTheme} from '../hooks/useTheme';
import {t} from '../hooks/useStrings';
import {useNavigation} from '../navigation/navigation';
import {MdgBridge} from '../native/MdgBridge';

export function SavesScreen(): React.JSX.Element {
  const {pop} = useNavigation();
  const {palette} = useTheme();
  const [entries, setEntries] = useState<string[]>([]);

  useEffect(() => {
    const subscription = BackHandler.addEventListener('hardwareBackPress', () => {
      pop();
      return true;
    });
    void MdgBridge.getSaveEntries()
      .then(setEntries)
      .catch(() => setEntries([]));
    return () => subscription.remove();
  }, [pop]);

  return (
    <Screen title={t('saves_title')} onBack={pop}>
      <Text style={[subtitle, {color: palette.textSecondary}]}>
        {entries.length === 0 ? t('saves_unavailable_body') : t('saves_title')}
      </Text>
      {entries.length === 0 ? (
        <EmptyState
          icon="save"
          title={t('saves_unavailable_title')}
          body={t('saves_why_body')}
        />
      ) : (
        <Card>
          <View style={{padding: 4}}>
            {entries.map(entry => (
              <ListItem key={entry} title={entry} icon="save" />
            ))}
          </View>
        </Card>
      )}
      <Text style={[subtitle, {color: palette.textTertiary}]}>{t('saves_why_body')}</Text>
    </Screen>
  );
}

const subtitle = {fontSize: 13, lineHeight: 18, paddingHorizontal: 16};
