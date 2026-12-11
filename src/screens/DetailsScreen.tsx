/**
 * Detalhes do jogo: capa, jogar, favoritar, trocar executável, acesso às
 * configurações por jogo, controles e saves. Espelha DetailsScreen.kt.
 */
import React from 'react';
import {BackHandler, StyleSheet, Text, View} from 'react-native';
import {useEffect} from 'react';
import {Button} from '../components/Button';
import {Card, CardHeader} from '../components/Card';
import {CoverImage} from '../components/CoverImage';
import {ListItem} from '../components/ListItem';
import {Screen} from '../components/Screen';
import {useTheme} from '../hooks/useTheme';
import {t} from '../hooks/useStrings';
import {useNavigation} from '../navigation/navigation';
import {MdgBridge} from '../native/MdgBridge';
import {useSnapshotOrDefault} from '../store/useMdgStore';
import {EmptyState} from '../components/Feedback';

export function DetailsScreen(): React.JSX.Element {
  const snapshot = useSnapshotOrDefault();
  const {palette, spacing, radius, typography} = useTheme();
  const {pop, push} = useNavigation();
  const game = snapshot.selectedGame;

  useEffect(() => {
    const subscription = BackHandler.addEventListener('hardwareBackPress', () => {
      pop();
      return true;
    });
    return () => subscription.remove();
  }, [pop]);

  if (game == null) {
    return (
      <Screen title={t('details_title')} onBack={pop}>
        <EmptyState icon="alert-circle" title={t('error_generic_title')} body={t('library_no_results_body')} />
      </Screen>
    );
  }

  const isFavorite = snapshot.settings.favorites.includes(game.key);
  const override = snapshot.settings.gameOverrides[game.key] ?? null;
  const coverWidth = Math.min(220, 180);

  return (
    <Screen title={t('details_title')} onBack={pop}>
      <View style={[styles.hero, {gap: spacing.lg}]}>
        <CoverImage game={game} width={coverWidth} />
        <View style={styles.heroInfo}>
          <Text
            style={[typography.display, {color: palette.text, fontSize: 24}]}
            accessible={true}
            accessibilityRole="header">
            {game.name}
          </Text>
          <Text style={[typography.bodySmall, {color: palette.textTertiary, marginTop: 4}]}>
            {game.folderLabel}
          </Text>
          <View style={[styles.heroActions, {marginTop: spacing.md + 2, gap: spacing.sm + 2}]}>
            <Button
              title={t('game_play')}
              icon="play"
              onPress={() => {
                void MdgBridge.startGame(game.key);
              }}
              haptic={true}
              accessibilityLabel={`${t('game_play')} ${game.name}`}
            />
            <Button
              title={isFavorite ? t('game_unfavorite') : t('game_favorite')}
              icon="star"
              variant="tonal"
              onPress={() => void MdgBridge.toggleFavorite(game.key)}
            />
          </View>
        </View>
      </View>

      {override != null && (
        <Text style={[typography.label, {color: palette.accent, marginTop: spacing.md}]}>
          {t('game_override_active')}
        </Text>
      )}

      <Card style={{marginTop: spacing.md + 4}}>
        <CardHeader icon="sliders" title={t('details_per_game')} />
        <View style={{padding: 4}}>
          <ListItem
            title={t('game_settings')}
            icon="sliders"
            onPress={() => push({name: 'gameSettings'})}
          />
          <ListItem title={t('nav_controls')} icon="gamepad" onPress={() => push({name: 'controls'})} />
          <ListItem title={t('game_save_states')} icon="save" onPress={() => push({name: 'saves'})} />
        </View>
      </Card>

      <Card style={{marginTop: spacing.md}}>
        <CardHeader icon="info" title={t('details_about_game')} />
        <View style={{padding: 4}}>
          <ListItem title={t('details_file')} subtitle={game.relativeExe} />
          <ListItem
            title={t('details_folder')}
            subtitle={t('details_folder_summary')}
            value={game.folderLabel}
          />
          {game.allExecutables.length > 1 && (
            <ListItem
              title={t('game_settings_executable')}
              subtitle={t('game_settings_executable_summary')}
            />
          )}
        </View>
        {game.allExecutables.length > 1 && (
          <View style={{padding: 4, paddingTop: 0}}>
            {game.allExecutables.map(exe => (
              <ListItem
                key={exe}
                title={exe}
                onPress={() => void MdgBridge.setGameExecutable(game.key, exe)}
                value={exe === game.relativeExe ? '✓' : undefined}
              />
            ))}
          </View>
        )}
      </Card>

      <Text style={[typography.bodySmall, {color: palette.textTertiary, marginTop: spacing.md}]}>
        {t('details_apply_hint')}
      </Text>
      <View style={{height: radius.sm}} />
    </Screen>
  );
}

const styles = StyleSheet.create({
  hero: {
    flexDirection: 'row',
    flexWrap: 'wrap',
    alignItems: 'flex-start',
    paddingTop: 8,
  },
  heroInfo: {
    flex: 1,
    minWidth: 200,
  },
  heroActions: {
    flexDirection: 'row',
    flexWrap: 'wrap',
  },
});
