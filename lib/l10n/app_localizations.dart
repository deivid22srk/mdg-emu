import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:flutter/widgets.dart';
import 'package:flutter_localizations/flutter_localizations.dart';
import 'package:intl/intl.dart' as intl;

import 'app_localizations_en.dart';
import 'app_localizations_pt.dart';

// ignore_for_file: type=lint

/// Callers can lookup localized strings with an instance of AppLoc
/// returned by `AppLoc.of(context)`.
///
/// Applications need to include `AppLoc.delegate()` in their app's
/// `localizationDelegates` list, and the locales they support in the app's
/// `supportedLocales` list. For example:
///
/// ```dart
/// import 'l10n/app_localizations.dart';
///
/// return MaterialApp(
///   localizationsDelegates: AppLoc.localizationsDelegates,
///   supportedLocales: AppLoc.supportedLocales,
///   home: MyApplicationHome(),
/// );
/// ```
///
/// ## Update pubspec.yaml
///
/// Please make sure to update your pubspec.yaml to include the following
/// packages:
///
/// ```yaml
/// dependencies:
///   # Internationalization support.
///   flutter_localizations:
///     sdk: flutter
///   intl: any # Use the pinned version from flutter_localizations
///
///   # Rest of dependencies
/// ```
///
/// ## iOS Applications
///
/// iOS applications define key application metadata, including supported
/// locales, in an Info.plist file that is built into the application bundle.
/// To configure the locales supported by your app, you’ll need to edit this
/// file.
///
/// First, open your project’s ios/Runner.xcworkspace Xcode workspace file.
/// Then, in the Project Navigator, open the Info.plist file under the Runner
/// project’s Runner folder.
///
/// Next, select the Information Property List item, select Add Item from the
/// Editor menu, then select Localizations from the pop-up menu.
///
/// Select and expand the newly-created Localizations item then, for each
/// locale your application supports, add a new item and select the locale
/// you wish to add from the pop-up menu in the Value field. This list should
/// be consistent with the languages listed in the AppLoc.supportedLocales
/// property.
abstract class AppLoc {
  AppLoc(String locale)
    : localeName = intl.Intl.canonicalizedLocale(locale.toString());

  final String localeName;

  static AppLoc of(BuildContext context) {
    return Localizations.of<AppLoc>(context, AppLoc)!;
  }

  static const LocalizationsDelegate<AppLoc> delegate = _AppLocDelegate();

  /// A list of this localizations delegate along with the default localizations
  /// delegates.
  ///
  /// Returns a list of localizations delegates containing this delegate along with
  /// GlobalMaterialLocalizations.delegates.
  ///
  /// Additional delegates can be added by appending to this list in
  /// MaterialApp. This list does not have to be used at all if a custom list
  /// of delegates is preferred or required.
  static const List<LocalizationsDelegate<dynamic>> localizationsDelegates =
      <LocalizationsDelegate<dynamic>>[
        delegate,
        ...GlobalMaterialLocalizations.delegates,
      ];

  /// A list of this localizations delegate's supported locales.
  static const List<Locale> supportedLocales = <Locale>[
    Locale('en'),
    Locale('pt'),
  ];

  /// No description provided for @appTagline.
  ///
  /// In pt, this message translates to:
  /// **'Emulador de Direct3D 8 para Android'**
  String get appTagline;

  /// No description provided for @navLibrary.
  ///
  /// In pt, this message translates to:
  /// **'Biblioteca'**
  String get navLibrary;

  /// No description provided for @navSettings.
  ///
  /// In pt, this message translates to:
  /// **'Configurações'**
  String get navSettings;

  /// No description provided for @actionBack.
  ///
  /// In pt, this message translates to:
  /// **'Voltar'**
  String get actionBack;

  /// No description provided for @actionCancel.
  ///
  /// In pt, this message translates to:
  /// **'Cancelar'**
  String get actionCancel;

  /// No description provided for @actionChangeFolder.
  ///
  /// In pt, this message translates to:
  /// **'Trocar pasta'**
  String get actionChangeFolder;

  /// No description provided for @actionChooseFolder.
  ///
  /// In pt, this message translates to:
  /// **'Escolher pasta'**
  String get actionChooseFolder;

  /// No description provided for @actionClear.
  ///
  /// In pt, this message translates to:
  /// **'Limpar'**
  String get actionClear;

  /// No description provided for @actionClose.
  ///
  /// In pt, this message translates to:
  /// **'Fechar'**
  String get actionClose;

  /// No description provided for @actionContinue.
  ///
  /// In pt, this message translates to:
  /// **'Continuar'**
  String get actionContinue;

  /// No description provided for @actionDelete.
  ///
  /// In pt, this message translates to:
  /// **'Excluir'**
  String get actionDelete;

  /// No description provided for @actionDiscard.
  ///
  /// In pt, this message translates to:
  /// **'Descartar'**
  String get actionDiscard;

  /// No description provided for @actionDone.
  ///
  /// In pt, this message translates to:
  /// **'Concluir'**
  String get actionDone;

  /// No description provided for @actionMore.
  ///
  /// In pt, this message translates to:
  /// **'Mais ações'**
  String get actionMore;

  /// No description provided for @actionQuitGame.
  ///
  /// In pt, this message translates to:
  /// **'Sair'**
  String get actionQuitGame;

  /// No description provided for @actionRescan.
  ///
  /// In pt, this message translates to:
  /// **'Reanalisar'**
  String get actionRescan;

  /// No description provided for @actionReset.
  ///
  /// In pt, this message translates to:
  /// **'Restaurar'**
  String get actionReset;

  /// No description provided for @actionResume.
  ///
  /// In pt, this message translates to:
  /// **'Retomar'**
  String get actionResume;

  /// No description provided for @actionRetry.
  ///
  /// In pt, this message translates to:
  /// **'Tentar de novo'**
  String get actionRetry;

  /// No description provided for @actionSave.
  ///
  /// In pt, this message translates to:
  /// **'Salvar'**
  String get actionSave;

  /// No description provided for @actionSkip.
  ///
  /// In pt, this message translates to:
  /// **'Pular'**
  String get actionSkip;

  /// No description provided for @actionTest.
  ///
  /// In pt, this message translates to:
  /// **'Testar'**
  String get actionTest;

  /// No description provided for @onboardingWelcomeTitle.
  ///
  /// In pt, this message translates to:
  /// **'Seu jogo, no seu ritmo'**
  String get onboardingWelcomeTitle;

  /// No description provided for @onboardingWelcomeBody.
  ///
  /// In pt, this message translates to:
  /// **'Uma biblioteca pensada para o celular, com ajustes que realmente chegam ao núcleo de emulação.'**
  String get onboardingWelcomeBody;

  /// No description provided for @onboardingPageIndicator.
  ///
  /// In pt, this message translates to:
  /// **'Página {n} de {total}'**
  String onboardingPageIndicator(int n, int total);

  /// No description provided for @onboardingFeatureLibrary.
  ///
  /// In pt, this message translates to:
  /// **'Biblioteca de verdade'**
  String get onboardingFeatureLibrary;

  /// No description provided for @onboardingFeatureLibraryBody.
  ///
  /// In pt, this message translates to:
  /// **'Varre a pasta escolhida, encontra os .exe e usa capas locais quando existem.'**
  String get onboardingFeatureLibraryBody;

  /// No description provided for @onboardingFeatureReal.
  ///
  /// In pt, this message translates to:
  /// **'Sem configuração placebo'**
  String get onboardingFeatureReal;

  /// No description provided for @onboardingFeatureRealBody.
  ///
  /// In pt, this message translates to:
  /// **'Só aparece o que o núcleo suporta; o que ainda não existe é dito com clareza.'**
  String get onboardingFeatureRealBody;

  /// No description provided for @onboardingFolderTitle.
  ///
  /// In pt, this message translates to:
  /// **'Onde estão os jogos?'**
  String get onboardingFolderTitle;

  /// No description provided for @onboardingFolderBody.
  ///
  /// In pt, this message translates to:
  /// **'Escolha a pasta que contém o .exe do jogo e os arquivos de dados. O acesso é feito pelo seletor de pastas do Android.'**
  String get onboardingFolderBody;

  /// No description provided for @onboardingFolderSelectedLabel.
  ///
  /// In pt, this message translates to:
  /// **'Pasta escolhida'**
  String get onboardingFolderSelectedLabel;

  /// No description provided for @onboardingNoFolder.
  ///
  /// In pt, this message translates to:
  /// **'Nenhuma pasta escolhida ainda'**
  String get onboardingNoFolder;

  /// No description provided for @onboardingFolderHint.
  ///
  /// In pt, this message translates to:
  /// **'A permissão é durável: o app continua lendo a pasta depois de reiniciar.'**
  String get onboardingFolderHint;

  /// No description provided for @onboardingPermissionAllFiles.
  ///
  /// In pt, this message translates to:
  /// **'Para jogar, o app precisa de acesso a todos os arquivos — ele pede essa permissão ao escolher a pasta.'**
  String get onboardingPermissionAllFiles;

  /// No description provided for @onboardingThemeTitle.
  ///
  /// In pt, this message translates to:
  /// **'Do seu jeito'**
  String get onboardingThemeTitle;

  /// No description provided for @onboardingThemeBody.
  ///
  /// In pt, this message translates to:
  /// **'Escolha o tema agora; você pode mudar quando quiser nas configurações.'**
  String get onboardingThemeBody;

  /// No description provided for @onboardingFinish.
  ///
  /// In pt, this message translates to:
  /// **'Começar a usar'**
  String get onboardingFinish;

  /// No description provided for @libraryTitle.
  ///
  /// In pt, this message translates to:
  /// **'Meus jogos'**
  String get libraryTitle;

  /// No description provided for @librarySubtitle.
  ///
  /// In pt, this message translates to:
  /// **'Toque num jogo para ver os detalhes.'**
  String get librarySubtitle;

  /// No description provided for @libraryScanning.
  ///
  /// In pt, this message translates to:
  /// **'Procurando jogos…'**
  String get libraryScanning;

  /// No description provided for @libraryScanningHint.
  ///
  /// In pt, this message translates to:
  /// **'Varrendo a pasta escolhida em segundo plano.'**
  String get libraryScanningHint;

  /// No description provided for @librarySearchHint.
  ///
  /// In pt, this message translates to:
  /// **'Buscar jogos'**
  String get librarySearchHint;

  /// No description provided for @libraryRecent.
  ///
  /// In pt, this message translates to:
  /// **'Jogados recentemente'**
  String get libraryRecent;

  /// No description provided for @libraryEmptyTitle.
  ///
  /// In pt, this message translates to:
  /// **'Sua biblioteca está vazia'**
  String get libraryEmptyTitle;

  /// No description provided for @libraryEmptyBody.
  ///
  /// In pt, this message translates to:
  /// **'Escolha a pasta que contém o .exe do jogo para começar.'**
  String get libraryEmptyBody;

  /// No description provided for @libraryEmptyFolder.
  ///
  /// In pt, this message translates to:
  /// **'Nenhum .exe encontrado em {folder}.'**
  String libraryEmptyFolder(String folder);

  /// No description provided for @libraryNoResultsTitle.
  ///
  /// In pt, this message translates to:
  /// **'Nada encontrado'**
  String get libraryNoResultsTitle;

  /// No description provided for @libraryNoResultsBody.
  ///
  /// In pt, this message translates to:
  /// **'Tente outro nome, limpe os filtros ou reanalisar a pasta.'**
  String get libraryNoResultsBody;

  /// No description provided for @libraryErrorTitle.
  ///
  /// In pt, this message translates to:
  /// **'Não foi possível ler a pasta'**
  String get libraryErrorTitle;

  /// No description provided for @libraryErrorBody.
  ///
  /// In pt, this message translates to:
  /// **'A permissão pode ter sido revogada. Escolha a pasta outra vez.'**
  String get libraryErrorBody;

  /// No description provided for @libraryAddFolder.
  ///
  /// In pt, this message translates to:
  /// **'Adicionar pasta'**
  String get libraryAddFolder;

  /// No description provided for @filterAll.
  ///
  /// In pt, this message translates to:
  /// **'Todos'**
  String get filterAll;

  /// No description provided for @filterFavorites.
  ///
  /// In pt, this message translates to:
  /// **'Favoritos'**
  String get filterFavorites;

  /// No description provided for @sortName.
  ///
  /// In pt, this message translates to:
  /// **'Nome'**
  String get sortName;

  /// No description provided for @sortRecent.
  ///
  /// In pt, this message translates to:
  /// **'Recentes'**
  String get sortRecent;

  /// No description provided for @libraryCount.
  ///
  /// In pt, this message translates to:
  /// **'{n, plural, one{{n} jogo} other{{n} jogos}}'**
  String libraryCount(int n);

  /// No description provided for @installSectionTitle.
  ///
  /// In pt, this message translates to:
  /// **'Para instalar'**
  String get installSectionTitle;

  /// No description provided for @installButton.
  ///
  /// In pt, this message translates to:
  /// **'Instalar'**
  String get installButton;

  /// No description provided for @installKindZip.
  ///
  /// In pt, this message translates to:
  /// **'Arquivo ZIP'**
  String get installKindZip;

  /// No description provided for @installKindCd.
  ///
  /// In pt, this message translates to:
  /// **'Imagem de CD (BIN/CUE)'**
  String get installKindCd;

  /// No description provided for @installKindIso.
  ///
  /// In pt, this message translates to:
  /// **'Imagem ISO'**
  String get installKindIso;

  /// No description provided for @installCalculatingTitle.
  ///
  /// In pt, this message translates to:
  /// **'Preparando {name}…'**
  String installCalculatingTitle(String name);

  /// No description provided for @installCalculating.
  ///
  /// In pt, this message translates to:
  /// **'Calculando o tamanho do jogo e o espaço necessário…'**
  String get installCalculating;

  /// No description provided for @installConfirmTitle.
  ///
  /// In pt, this message translates to:
  /// **'Instalar {name}?'**
  String installConfirmTitle(String name);

  /// No description provided for @installConfirmBody.
  ///
  /// In pt, this message translates to:
  /// **'Vai extrair {name} para a pasta de jogos (pasta “{folder}”). Precisa de {needs} livres no celular (tem {free}).'**
  String installConfirmBody(
    String name,
    String needs,
    String free,
    String folder,
  );

  /// No description provided for @installKeepSource.
  ///
  /// In pt, this message translates to:
  /// **'Manter o arquivo original'**
  String get installKeepSource;

  /// No description provided for @installProgressTitle.
  ///
  /// In pt, this message translates to:
  /// **'Instalando {name}'**
  String installProgressTitle(String name);

  /// No description provided for @installPhaseZip.
  ///
  /// In pt, this message translates to:
  /// **'Extraindo o arquivo ZIP…'**
  String get installPhaseZip;

  /// No description provided for @installPhaseCd.
  ///
  /// In pt, this message translates to:
  /// **'Extraindo a imagem de CD…'**
  String get installPhaseCd;

  /// No description provided for @installPhaseCab.
  ///
  /// In pt, this message translates to:
  /// **'Extraindo os arquivos do jogo…'**
  String get installPhaseCab;

  /// No description provided for @installPhaseFinishing.
  ///
  /// In pt, this message translates to:
  /// **'Finalizando…'**
  String get installPhaseFinishing;

  /// No description provided for @installProgressBytes.
  ///
  /// In pt, this message translates to:
  /// **'{done} de {total}'**
  String installProgressBytes(String done, String total);

  /// No description provided for @installProgressFiles.
  ///
  /// In pt, this message translates to:
  /// **'arquivos'**
  String get installProgressFiles;

  /// No description provided for @installDone.
  ///
  /// In pt, this message translates to:
  /// **'{name} instalado'**
  String installDone(String name);

  /// No description provided for @installFailedTitle.
  ///
  /// In pt, this message translates to:
  /// **'A instalação falhou'**
  String get installFailedTitle;

  /// No description provided for @convertTitle.
  ///
  /// In pt, this message translates to:
  /// **'Converter para ISO'**
  String get convertTitle;

  /// No description provided for @convertButton.
  ///
  /// In pt, this message translates to:
  /// **'Converter para ISO'**
  String get convertButton;

  /// No description provided for @convertSourceDetected.
  ///
  /// In pt, this message translates to:
  /// **'Detectado: {source}'**
  String convertSourceDetected(String source);

  /// No description provided for @convertNameLabel.
  ///
  /// In pt, this message translates to:
  /// **'Nome do jogo'**
  String get convertNameLabel;

  /// No description provided for @convertNameHint.
  ///
  /// In pt, this message translates to:
  /// **'O nome vai dentro do ISO e aparece na biblioteca.'**
  String get convertNameHint;

  /// No description provided for @convertCoverLabel.
  ///
  /// In pt, this message translates to:
  /// **'Capa'**
  String get convertCoverLabel;

  /// No description provided for @convertCoverChoose.
  ///
  /// In pt, this message translates to:
  /// **'Escolher capa'**
  String get convertCoverChoose;

  /// No description provided for @convertCoverRemove.
  ///
  /// In pt, this message translates to:
  /// **'Remover capa'**
  String get convertCoverRemove;

  /// No description provided for @convertCoverResizing.
  ///
  /// In pt, this message translates to:
  /// **'Preparando a capa…'**
  String get convertCoverResizing;

  /// No description provided for @convertCoverHint.
  ///
  /// In pt, this message translates to:
  /// **'A capa vai dentro do ISO e aparece na biblioteca mesmo depois de limpar os dados do app.'**
  String get convertCoverHint;

  /// No description provided for @convertOutputLabel.
  ///
  /// In pt, this message translates to:
  /// **'Arquivo de saída'**
  String get convertOutputLabel;

  /// No description provided for @convertRunningTitle.
  ///
  /// In pt, this message translates to:
  /// **'Convertendo {name}'**
  String convertRunningTitle(String name);

  /// No description provided for @convertPhaseReading.
  ///
  /// In pt, this message translates to:
  /// **'Lendo a imagem de CD…'**
  String get convertPhaseReading;

  /// No description provided for @convertPhaseWriting.
  ///
  /// In pt, this message translates to:
  /// **'Escrevendo o ISO…'**
  String get convertPhaseWriting;

  /// No description provided for @convertDone.
  ///
  /// In pt, this message translates to:
  /// **'{name} convertido'**
  String convertDone(String name);

  /// No description provided for @convertFailedTitle.
  ///
  /// In pt, this message translates to:
  /// **'A conversão falhou'**
  String get convertFailedTitle;

  /// No description provided for @convertBackToLibrary.
  ///
  /// In pt, this message translates to:
  /// **'Voltar para a biblioteca'**
  String get convertBackToLibrary;

  /// No description provided for @convertCancelConfirmTitle.
  ///
  /// In pt, this message translates to:
  /// **'Cancelar a conversão?'**
  String get convertCancelConfirmTitle;

  /// No description provided for @convertCancelConfirmBody.
  ///
  /// In pt, this message translates to:
  /// **'O arquivo parcial será apagado e a conversão terá que recomeçar do início.'**
  String get convertCancelConfirmBody;

  /// No description provided for @convertCancelAction.
  ///
  /// In pt, this message translates to:
  /// **'Cancelar conversão'**
  String get convertCancelAction;

  /// No description provided for @convertDiscardConfirmTitle.
  ///
  /// In pt, this message translates to:
  /// **'Descartar as alterações?'**
  String get convertDiscardConfirmTitle;

  /// No description provided for @convertDiscardConfirmBody.
  ///
  /// In pt, this message translates to:
  /// **'O nome e a capa escolhidos serão perdidos.'**
  String get convertDiscardConfirmBody;

  /// No description provided for @detailsTitle.
  ///
  /// In pt, this message translates to:
  /// **'Detalhes'**
  String get detailsTitle;

  /// No description provided for @detailsNoGameBody.
  ///
  /// In pt, this message translates to:
  /// **'Nenhum jogo foi selecionado. Volte para a biblioteca e toque num jogo.'**
  String get detailsNoGameBody;

  /// No description provided for @detailsSubtitle.
  ///
  /// In pt, this message translates to:
  /// **'Informações e configurações do jogo'**
  String get detailsSubtitle;

  /// No description provided for @detailsQuickSettings.
  ///
  /// In pt, this message translates to:
  /// **'Configuração efetiva'**
  String get detailsQuickSettings;

  /// No description provided for @detailsPerGame.
  ///
  /// In pt, this message translates to:
  /// **'Configurações por jogo'**
  String get detailsPerGame;

  /// No description provided for @detailsAboutGame.
  ///
  /// In pt, this message translates to:
  /// **'Sobre o jogo'**
  String get detailsAboutGame;

  /// No description provided for @detailsFile.
  ///
  /// In pt, this message translates to:
  /// **'Arquivo'**
  String get detailsFile;

  /// No description provided for @detailsFolder.
  ///
  /// In pt, this message translates to:
  /// **'Pasta'**
  String get detailsFolder;

  /// No description provided for @detailsFolderSummary.
  ///
  /// In pt, this message translates to:
  /// **'Gerenciar pastas'**
  String get detailsFolderSummary;

  /// No description provided for @detailsApplyHint.
  ///
  /// In pt, this message translates to:
  /// **'CPU e resolução valem no próximo início. O limite do laço pode ser alterado na hora.'**
  String get detailsApplyHint;

  /// No description provided for @gamePlay.
  ///
  /// In pt, this message translates to:
  /// **'Jogar'**
  String get gamePlay;

  /// No description provided for @gameFavorite.
  ///
  /// In pt, this message translates to:
  /// **'Favoritar'**
  String get gameFavorite;

  /// No description provided for @gameUnfavorite.
  ///
  /// In pt, this message translates to:
  /// **'Remover dos favoritos'**
  String get gameUnfavorite;

  /// No description provided for @gameSettings.
  ///
  /// In pt, this message translates to:
  /// **'Configurações do jogo'**
  String get gameSettings;

  /// No description provided for @gameFolder.
  ///
  /// In pt, this message translates to:
  /// **'Pasta do jogo'**
  String get gameFolder;

  /// No description provided for @gameSaveStates.
  ///
  /// In pt, this message translates to:
  /// **'Estados salvos'**
  String get gameSaveStates;

  /// No description provided for @gameGlobal.
  ///
  /// In pt, this message translates to:
  /// **'Padrão global'**
  String get gameGlobal;

  /// No description provided for @gameOverrideActive.
  ///
  /// In pt, this message translates to:
  /// **'Override ativo'**
  String get gameOverrideActive;

  /// No description provided for @drawerOpenMenu.
  ///
  /// In pt, this message translates to:
  /// **'Abrir menu do jogo'**
  String get drawerOpenMenu;

  /// No description provided for @drawerCategoryGame.
  ///
  /// In pt, this message translates to:
  /// **'Jogo'**
  String get drawerCategoryGame;

  /// No description provided for @drawerRestartGame.
  ///
  /// In pt, this message translates to:
  /// **'Reiniciar'**
  String get drawerRestartGame;

  /// No description provided for @drawerCategoryPerformance.
  ///
  /// In pt, this message translates to:
  /// **'Desempenho'**
  String get drawerCategoryPerformance;

  /// No description provided for @drawerCategoryControls.
  ///
  /// In pt, this message translates to:
  /// **'Controles'**
  String get drawerCategoryControls;

  /// No description provided for @drawerCategoryVideo.
  ///
  /// In pt, this message translates to:
  /// **'Vídeo'**
  String get drawerCategoryVideo;

  /// No description provided for @drawerCategorySystem.
  ///
  /// In pt, this message translates to:
  /// **'Sistema'**
  String get drawerCategorySystem;

  /// No description provided for @drawerControlMode.
  ///
  /// In pt, this message translates to:
  /// **'Modo de controle'**
  String get drawerControlMode;

  /// No description provided for @drawerControlGamepad.
  ///
  /// In pt, this message translates to:
  /// **'Gamepad'**
  String get drawerControlGamepad;

  /// No description provided for @drawerControlKeyboard.
  ///
  /// In pt, this message translates to:
  /// **'Teclado'**
  String get drawerControlKeyboard;

  /// No description provided for @drawerControlKeyboardAsGamepad.
  ///
  /// In pt, this message translates to:
  /// **'Teclado→Pad'**
  String get drawerControlKeyboardAsGamepad;

  /// No description provided for @drawerControlTouchMouse.
  ///
  /// In pt, this message translates to:
  /// **'Mouse'**
  String get drawerControlTouchMouse;

  /// No description provided for @touchMouseSectionSummary.
  ///
  /// In pt, this message translates to:
  /// **'Mouse por toque: mover o dedo move o cursor; toque curto clica, dois dedos clicam com o direito, toque duplo e segurar arrasta, dois dedos arrastando rola a página.'**
  String get touchMouseSectionSummary;

  /// No description provided for @touchMouseModeTrackpad.
  ///
  /// In pt, this message translates to:
  /// **'Trackpad'**
  String get touchMouseModeTrackpad;

  /// No description provided for @touchMouseModeAbsolute.
  ///
  /// In pt, this message translates to:
  /// **'Absoluto'**
  String get touchMouseModeAbsolute;

  /// No description provided for @touchMouseSensitivity.
  ///
  /// In pt, this message translates to:
  /// **'Sensibilidade'**
  String get touchMouseSensitivity;

  /// No description provided for @touchMouseAcceleration.
  ///
  /// In pt, this message translates to:
  /// **'Aceleração'**
  String get touchMouseAcceleration;

  /// No description provided for @touchMouseAccelerationOff.
  ///
  /// In pt, this message translates to:
  /// **'Desligada'**
  String get touchMouseAccelerationOff;

  /// No description provided for @touchMouseButtons.
  ///
  /// In pt, this message translates to:
  /// **'Botões na tela'**
  String get touchMouseButtons;

  /// No description provided for @touchMouseButtonsSummary.
  ///
  /// In pt, this message translates to:
  /// **'Botões esquerdo/direito nos cantos inferiores para segurar (arrastar com botão, menus que exigem botão solto).'**
  String get touchMouseButtonsSummary;

  /// No description provided for @touchMouseDrawerNote.
  ///
  /// In pt, this message translates to:
  /// **'O overlay de gamepad some neste modo — a tela inteira é a superfície do mouse. O gamepad físico continua funcionando.'**
  String get touchMouseDrawerNote;

  /// No description provided for @touchMouseLeftButton.
  ///
  /// In pt, this message translates to:
  /// **'Esq'**
  String get touchMouseLeftButton;

  /// No description provided for @touchMouseRightButton.
  ///
  /// In pt, this message translates to:
  /// **'Dir'**
  String get touchMouseRightButton;

  /// No description provided for @drawerKeyboardAsGamepadNote.
  ///
  /// In pt, this message translates to:
  /// **'As teclas do teclado funcionam como botões do gamepad (para jogos que só leem gamepad): WASD = analógico esquerdo, setas = D-pad, I/J/K/L = Y/X/A/B, Q/E = LB/RB, ENTER = Start, ESC = Select. O analógico é digital (tecla apertada = tudo ou nada).'**
  String get drawerKeyboardAsGamepadNote;

  /// No description provided for @drawerControlModeSummary.
  ///
  /// In pt, this message translates to:
  /// **'Vale ao vivo: o overlay troca sem reiniciar o jogo.'**
  String get drawerControlModeSummary;

  /// No description provided for @drawerStickKeys.
  ///
  /// In pt, this message translates to:
  /// **'Analógico esquerdo'**
  String get drawerStickKeys;

  /// No description provided for @drawerStickKeysSummary.
  ///
  /// In pt, this message translates to:
  /// **'Quando mapeado, o analógico esquerdo dispara teclas em vez de mandar o eixo. Diagonais pressionam duas teclas.'**
  String get drawerStickKeysSummary;

  /// No description provided for @drawerStickOff.
  ///
  /// In pt, this message translates to:
  /// **'Desligado'**
  String get drawerStickOff;

  /// No description provided for @drawerStickWasd.
  ///
  /// In pt, this message translates to:
  /// **'WASD'**
  String get drawerStickWasd;

  /// No description provided for @drawerStickArrows.
  ///
  /// In pt, this message translates to:
  /// **'Setas'**
  String get drawerStickArrows;

  /// No description provided for @drawerKeyboardNote.
  ///
  /// In pt, this message translates to:
  /// **'As teclas vão para o teclado DirectInput do jogo — funcionam nos jogos que leem o teclado (WASD, setas, atalhos).'**
  String get drawerKeyboardNote;

  /// No description provided for @drawerVideoResolutionNote.
  ///
  /// In pt, this message translates to:
  /// **'A resolução fica em Desempenho.'**
  String get drawerVideoResolutionNote;

  /// No description provided for @drawerMoveLabel.
  ///
  /// In pt, this message translates to:
  /// **'Mover'**
  String get drawerMoveLabel;

  /// No description provided for @drawerMoveUp.
  ///
  /// In pt, this message translates to:
  /// **'Mover para cima'**
  String get drawerMoveUp;

  /// No description provided for @drawerMoveDown.
  ///
  /// In pt, this message translates to:
  /// **'Mover para baixo'**
  String get drawerMoveDown;

  /// No description provided for @drawerMoveLeft.
  ///
  /// In pt, this message translates to:
  /// **'Mover para a esquerda'**
  String get drawerMoveLeft;

  /// No description provided for @drawerMoveRight.
  ///
  /// In pt, this message translates to:
  /// **'Mover para a direita'**
  String get drawerMoveRight;

  /// No description provided for @drawerPosition.
  ///
  /// In pt, this message translates to:
  /// **'Posição: {h}% horizontal, {v}% vertical'**
  String drawerPosition(int h, int v);

  /// No description provided for @controlEditorAdd.
  ///
  /// In pt, this message translates to:
  /// **'Adicionar controle'**
  String get controlEditorAdd;

  /// No description provided for @controlEditorHint.
  ///
  /// In pt, this message translates to:
  /// **'Arraste para mover (encaixa na grade); toque num controle para editar.'**
  String get controlEditorHint;

  /// No description provided for @controlEditorGridShow.
  ///
  /// In pt, this message translates to:
  /// **'Mostrar grade'**
  String get controlEditorGridShow;

  /// No description provided for @controlEditorGridHide.
  ///
  /// In pt, this message translates to:
  /// **'Ocultar grade'**
  String get controlEditorGridHide;

  /// No description provided for @controlEditorResetTitle.
  ///
  /// In pt, this message translates to:
  /// **'Restaurar padrão?'**
  String get controlEditorResetTitle;

  /// No description provided for @controlEditorResetText.
  ///
  /// In pt, this message translates to:
  /// **'Os controles deste perfil voltam ao padrão.'**
  String get controlEditorResetText;

  /// No description provided for @controlTypeButton.
  ///
  /// In pt, this message translates to:
  /// **'Botão'**
  String get controlTypeButton;

  /// No description provided for @controlTypeStick.
  ///
  /// In pt, this message translates to:
  /// **'Analógico'**
  String get controlTypeStick;

  /// No description provided for @controlTypeDpad.
  ///
  /// In pt, this message translates to:
  /// **'D-pad'**
  String get controlTypeDpad;

  /// No description provided for @controlElementAppearance.
  ///
  /// In pt, this message translates to:
  /// **'Aparência'**
  String get controlElementAppearance;

  /// No description provided for @controlElementType.
  ///
  /// In pt, this message translates to:
  /// **'Tipo'**
  String get controlElementType;

  /// No description provided for @controlElementTypeLocked.
  ///
  /// In pt, this message translates to:
  /// **'O tipo não muda depois de criado.'**
  String get controlElementTypeLocked;

  /// No description provided for @controlElementShape.
  ///
  /// In pt, this message translates to:
  /// **'Forma'**
  String get controlElementShape;

  /// No description provided for @controlShapeCircle.
  ///
  /// In pt, this message translates to:
  /// **'Círculo'**
  String get controlShapeCircle;

  /// No description provided for @controlShapeRoundRect.
  ///
  /// In pt, this message translates to:
  /// **'Retângulo arredondado'**
  String get controlShapeRoundRect;

  /// No description provided for @controlElementScale.
  ///
  /// In pt, this message translates to:
  /// **'Escala'**
  String get controlElementScale;

  /// No description provided for @controlElementScaleValue.
  ///
  /// In pt, this message translates to:
  /// **'Escala: {v}%'**
  String controlElementScaleValue(int v);

  /// No description provided for @controlElementOpacity.
  ///
  /// In pt, this message translates to:
  /// **'Opacidade'**
  String get controlElementOpacity;

  /// No description provided for @controlElementOpacityValue.
  ///
  /// In pt, this message translates to:
  /// **'Opacidade: {v}%'**
  String controlElementOpacityValue(int v);

  /// No description provided for @controlElementBehavior.
  ///
  /// In pt, this message translates to:
  /// **'Comportamento'**
  String get controlElementBehavior;

  /// No description provided for @controlElementLabel.
  ///
  /// In pt, this message translates to:
  /// **'Rótulo'**
  String get controlElementLabel;

  /// No description provided for @controlElementToggle.
  ///
  /// In pt, this message translates to:
  /// **'Alternar'**
  String get controlElementToggle;

  /// No description provided for @controlElementToggleSummary.
  ///
  /// In pt, this message translates to:
  /// **'Ligado, tocar alterna o estado. Desligado, o botão só vale enquanto segurado.'**
  String get controlElementToggleSummary;

  /// No description provided for @controlElementVisible.
  ///
  /// In pt, this message translates to:
  /// **'Visível'**
  String get controlElementVisible;

  /// No description provided for @controlElementVisibleSummary.
  ///
  /// In pt, this message translates to:
  /// **'Desligado, o controle some do overlay.'**
  String get controlElementVisibleSummary;

  /// No description provided for @controlElementPosition.
  ///
  /// In pt, this message translates to:
  /// **'Posição'**
  String get controlElementPosition;

  /// No description provided for @controlElementBindings.
  ///
  /// In pt, this message translates to:
  /// **'Ligações'**
  String get controlElementBindings;

  /// No description provided for @controlElementNoBindings.
  ///
  /// In pt, this message translates to:
  /// **'Nenhuma ligação — capture uma tecla ou um botão do gamepad.'**
  String get controlElementNoBindings;

  /// No description provided for @controlElementCapture.
  ///
  /// In pt, this message translates to:
  /// **'Capturar ligação'**
  String get controlElementCapture;

  /// No description provided for @controlElementListening.
  ///
  /// In pt, this message translates to:
  /// **'Pressione uma tecla ou um botão do gamepad…'**
  String get controlElementListening;

  /// No description provided for @controlElementBindingUnknown.
  ///
  /// In pt, this message translates to:
  /// **'Tecla não reconhecida — tente outra.'**
  String get controlElementBindingUnknown;

  /// No description provided for @controlElementBindingKeyboard.
  ///
  /// In pt, this message translates to:
  /// **'Teclado'**
  String get controlElementBindingKeyboard;

  /// No description provided for @controlElementBindingGamepad.
  ///
  /// In pt, this message translates to:
  /// **'Gamepad'**
  String get controlElementBindingGamepad;

  /// No description provided for @controlElementBindingClear.
  ///
  /// In pt, this message translates to:
  /// **'Remover ligação {label}'**
  String controlElementBindingClear(String label);

  /// No description provided for @controlElementDelete.
  ///
  /// In pt, this message translates to:
  /// **'Excluir controle'**
  String get controlElementDelete;

  /// No description provided for @controlElementDeleteTitle.
  ///
  /// In pt, this message translates to:
  /// **'Excluir este controle?'**
  String get controlElementDeleteTitle;

  /// No description provided for @controlElementDeleteText.
  ///
  /// In pt, this message translates to:
  /// **'O controle {label} será removido do perfil.'**
  String controlElementDeleteText(String label);

  /// No description provided for @controlElementDiscardTitle.
  ///
  /// In pt, this message translates to:
  /// **'Descartar alterações?'**
  String get controlElementDiscardTitle;

  /// No description provided for @controlElementDiscardText.
  ///
  /// In pt, this message translates to:
  /// **'As alterações não salvas serão perdidas.'**
  String get controlElementDiscardText;

  /// No description provided for @controlElementHidden.
  ///
  /// In pt, this message translates to:
  /// **'Oculto'**
  String get controlElementHidden;

  /// No description provided for @settingsTitle.
  ///
  /// In pt, this message translates to:
  /// **'Configurações'**
  String get settingsTitle;

  /// No description provided for @settingsSubtitle.
  ///
  /// In pt, this message translates to:
  /// **'Ajustes globais do app e do núcleo'**
  String get settingsSubtitle;

  /// No description provided for @settingsAppearance.
  ///
  /// In pt, this message translates to:
  /// **'Aparência'**
  String get settingsAppearance;

  /// No description provided for @settingsAppearanceSummary.
  ///
  /// In pt, this message translates to:
  /// **'Tema e idioma.'**
  String get settingsAppearanceSummary;

  /// No description provided for @settingsTheme.
  ///
  /// In pt, this message translates to:
  /// **'Tema'**
  String get settingsTheme;

  /// No description provided for @settingsThemeSystem.
  ///
  /// In pt, this message translates to:
  /// **'Sistema'**
  String get settingsThemeSystem;

  /// No description provided for @settingsThemeLight.
  ///
  /// In pt, this message translates to:
  /// **'Claro'**
  String get settingsThemeLight;

  /// No description provided for @settingsThemeDark.
  ///
  /// In pt, this message translates to:
  /// **'Escuro'**
  String get settingsThemeDark;

  /// No description provided for @settingsThemeAmoled.
  ///
  /// In pt, this message translates to:
  /// **'AMOLED'**
  String get settingsThemeAmoled;

  /// No description provided for @settingsPerformance.
  ///
  /// In pt, this message translates to:
  /// **'Desempenho'**
  String get settingsPerformance;

  /// No description provided for @settingsPerformanceSummary.
  ///
  /// In pt, this message translates to:
  /// **'Modo de CPU e limite do laço.'**
  String get settingsPerformanceSummary;

  /// No description provided for @settingsCpuMode.
  ///
  /// In pt, this message translates to:
  /// **'Modo de CPU'**
  String get settingsCpuMode;

  /// No description provided for @settingsCpuSummary.
  ///
  /// In pt, this message translates to:
  /// **'Recompilador JIT x86→AArch64 ou interpretador.'**
  String get settingsCpuSummary;

  /// No description provided for @settingsCpuSummaryShort.
  ///
  /// In pt, this message translates to:
  /// **'Recompilador ou interpretador.'**
  String get settingsCpuSummaryShort;

  /// No description provided for @settingsCpuJit.
  ///
  /// In pt, this message translates to:
  /// **'Recompilador JIT'**
  String get settingsCpuJit;

  /// No description provided for @settingsCpuInterp.
  ///
  /// In pt, this message translates to:
  /// **'Interpretador'**
  String get settingsCpuInterp;

  /// No description provided for @settingsCpuNotMeasured.
  ///
  /// In pt, this message translates to:
  /// **'O modo efetivo aparece depois do primeiro início do jogo.'**
  String get settingsCpuNotMeasured;

  /// No description provided for @settingsCpuEffective.
  ///
  /// In pt, this message translates to:
  /// **'No último início o núcleo aceitou: {mode}.'**
  String settingsCpuEffective(String mode);

  /// No description provided for @settingsCpuJitUnsupported.
  ///
  /// In pt, this message translates to:
  /// **'Este aparelho não permite executar memória gerada; o JIT cai no interpretador automaticamente.'**
  String get settingsCpuJitUnsupported;

  /// No description provided for @settingsCpuLiveHint.
  ///
  /// In pt, this message translates to:
  /// **'Trocar com o jogo aberto vale para o próximo início; o modo efetivo aparece no overlay.'**
  String get settingsCpuLiveHint;

  /// No description provided for @settingsFpsLimit.
  ///
  /// In pt, this message translates to:
  /// **'Limite do laço'**
  String get settingsFpsLimit;

  /// No description provided for @settingsFpsSummary.
  ///
  /// In pt, this message translates to:
  /// **'Controla a taxa do laço de emulação. Não é FPS de vídeo: a apresentação Android ainda não existe.'**
  String get settingsFpsSummary;

  /// No description provided for @settingsFpsSummaryShort.
  ///
  /// In pt, this message translates to:
  /// **'Taxa do laço de emulação.'**
  String get settingsFpsSummaryShort;

  /// No description provided for @settingsFpsNote.
  ///
  /// In pt, this message translates to:
  /// **'0 = sem limite. O núcleo lê o valor de volta e o aplica no loop.'**
  String get settingsFpsNote;

  /// No description provided for @settingsFpsUnlimited.
  ///
  /// In pt, this message translates to:
  /// **'Ilimitado'**
  String get settingsFpsUnlimited;

  /// No description provided for @settingsFpsValue.
  ///
  /// In pt, this message translates to:
  /// **'{n} fps'**
  String settingsFpsValue(int n);

  /// No description provided for @settingsVideo.
  ///
  /// In pt, this message translates to:
  /// **'Vídeo'**
  String get settingsVideo;

  /// No description provided for @settingsVideoSummary.
  ///
  /// In pt, this message translates to:
  /// **'Resolução interna do Direct3D 8.'**
  String get settingsVideoSummary;

  /// No description provided for @settingsResolution.
  ///
  /// In pt, this message translates to:
  /// **'Resolução interna'**
  String get settingsResolution;

  /// No description provided for @settingsResolutionSummary.
  ///
  /// In pt, this message translates to:
  /// **'Backbuffer entregue ao Direct3D 8.'**
  String get settingsResolutionSummary;

  /// No description provided for @settingsResolutionSummaryShort.
  ///
  /// In pt, this message translates to:
  /// **'Backbuffer interno do D3D8.'**
  String get settingsResolutionSummaryShort;

  /// No description provided for @settingsResolutionNative.
  ///
  /// In pt, this message translates to:
  /// **'Nativa'**
  String get settingsResolutionNative;

  /// No description provided for @settingsResolutionNote.
  ///
  /// In pt, this message translates to:
  /// **'Aplica ao reiniciar. “Nativa” usa o tamanho real da superfície.'**
  String get settingsResolutionNote;

  /// No description provided for @settingsDriver.
  ///
  /// In pt, this message translates to:
  /// **'Driver Vulkan (Turnip)'**
  String get settingsDriver;

  /// No description provided for @settingsDriverSummary.
  ///
  /// In pt, this message translates to:
  /// **'Driver Mesa Turnip personalizado, no formato de pacote AdrenoTools (.zip).'**
  String get settingsDriverSummary;

  /// No description provided for @settingsDriverSystem.
  ///
  /// In pt, this message translates to:
  /// **'Driver do sistema'**
  String get settingsDriverSystem;

  /// No description provided for @settingsDriverChoose.
  ///
  /// In pt, this message translates to:
  /// **'Escolher driver (.zip)'**
  String get settingsDriverChoose;

  /// No description provided for @settingsDriverRemove.
  ///
  /// In pt, this message translates to:
  /// **'Remover'**
  String get settingsDriverRemove;

  /// No description provided for @settingsDriverNote.
  ///
  /// In pt, this message translates to:
  /// **'O driver é extraído para o armazenamento do app e passa a valer no próximo início do jogo. Se o carregamento falhar, o jogo volta ao driver do sistema e o motivo aparece no Log.'**
  String get settingsDriverNote;

  /// No description provided for @settingsDriverMissing.
  ///
  /// In pt, this message translates to:
  /// **'O arquivo do driver selecionado não foi encontrado (foi apagado?). Escolha o pacote novamente.'**
  String get settingsDriverMissing;

  /// No description provided for @settingsDriverError.
  ///
  /// In pt, this message translates to:
  /// **'Falha ao instalar o driver: {error}'**
  String settingsDriverError(String error);

  /// No description provided for @settingsControls.
  ///
  /// In pt, this message translates to:
  /// **'Controles'**
  String get settingsControls;

  /// No description provided for @settingsControlsEnabled.
  ///
  /// In pt, this message translates to:
  /// **'Controles na tela'**
  String get settingsControlsEnabled;

  /// No description provided for @settingsControlsEnabledSummary.
  ///
  /// In pt, this message translates to:
  /// **'Mostra D-pad e botões durante o jogo.'**
  String get settingsControlsEnabledSummary;

  /// No description provided for @settingsTouchOpacity.
  ///
  /// In pt, this message translates to:
  /// **'Opacidade dos controles'**
  String get settingsTouchOpacity;

  /// No description provided for @settingsTouchScale.
  ///
  /// In pt, this message translates to:
  /// **'Tamanho dos controles'**
  String get settingsTouchScale;

  /// No description provided for @settingsLeftHanded.
  ///
  /// In pt, this message translates to:
  /// **'Layout canhoto'**
  String get settingsLeftHanded;

  /// No description provided for @settingsLeftHandedSummary.
  ///
  /// In pt, this message translates to:
  /// **'Troca o D-pad e os botões de face de lado.'**
  String get settingsLeftHandedSummary;

  /// No description provided for @settingsHaptics.
  ///
  /// In pt, this message translates to:
  /// **'Vibração ao tocar'**
  String get settingsHaptics;

  /// No description provided for @settingsHapticsSummary.
  ///
  /// In pt, this message translates to:
  /// **'Feedback tátil nos controles touch.'**
  String get settingsHapticsSummary;

  /// No description provided for @settingsAnalogSticks.
  ///
  /// In pt, this message translates to:
  /// **'Analógicos'**
  String get settingsAnalogSticks;

  /// No description provided for @settingsAnalogSticksSummary.
  ///
  /// In pt, this message translates to:
  /// **'Mostra os dois analógicos virtuais durante o jogo.'**
  String get settingsAnalogSticksSummary;

  /// No description provided for @settingsGamepad.
  ///
  /// In pt, this message translates to:
  /// **'Gamepad físico'**
  String get settingsGamepad;

  /// No description provided for @settingsShowFps.
  ///
  /// In pt, this message translates to:
  /// **'Mostrar FPS e estatísticas'**
  String get settingsShowFps;

  /// No description provided for @settingsShowFpsSummary.
  ///
  /// In pt, this message translates to:
  /// **'Chip com FPS, instruções e modo de CPU durante o jogo.'**
  String get settingsShowFpsSummary;

  /// No description provided for @settingsSystem.
  ///
  /// In pt, this message translates to:
  /// **'Sistema'**
  String get settingsSystem;

  /// No description provided for @settingsSystemSummary.
  ///
  /// In pt, this message translates to:
  /// **'Pasta, idioma e sobre o app.'**
  String get settingsSystemSummary;

  /// No description provided for @settingsLanguage.
  ///
  /// In pt, this message translates to:
  /// **'Idioma do app'**
  String get settingsLanguage;

  /// No description provided for @settingsLanguageSummary.
  ///
  /// In pt, this message translates to:
  /// **'Idioma só deste app (Android 13+).'**
  String get settingsLanguageSummary;

  /// No description provided for @settingsLanguageSystem.
  ///
  /// In pt, this message translates to:
  /// **'Sistema'**
  String get settingsLanguageSystem;

  /// No description provided for @settingsAdvanced.
  ///
  /// In pt, this message translates to:
  /// **'Avançado'**
  String get settingsAdvanced;

  /// No description provided for @settingsAdvancedSummary.
  ///
  /// In pt, this message translates to:
  /// **'Restaurar padrões, logs e diagnóstico.'**
  String get settingsAdvancedSummary;

  /// No description provided for @settingsApplyRestartHint.
  ///
  /// In pt, this message translates to:
  /// **'CPU e resolução são aplicadas quando o jogo iniciar de novo.'**
  String get settingsApplyRestartHint;

  /// No description provided for @settingsRestoreDefaults.
  ///
  /// In pt, this message translates to:
  /// **'Restaurar preferências'**
  String get settingsRestoreDefaults;

  /// No description provided for @settingsRestoreSummary.
  ///
  /// In pt, this message translates to:
  /// **'Volta tema, CPU, vídeo, controles e overrides aos padrões. Mantém pasta, favoritos e recentes.'**
  String get settingsRestoreSummary;

  /// No description provided for @settingsRestoreConfirmTitle.
  ///
  /// In pt, this message translates to:
  /// **'Restaurar padrões?'**
  String get settingsRestoreConfirmTitle;

  /// No description provided for @settingsRestoreConfirmBody.
  ///
  /// In pt, this message translates to:
  /// **'As preferências de comportamento voltam ao padrão. A pasta, os favoritos e os jogos recentes são preservados.'**
  String get settingsRestoreConfirmBody;

  /// No description provided for @gameSettingsTitle.
  ///
  /// In pt, this message translates to:
  /// **'Configurações do jogo'**
  String get gameSettingsTitle;

  /// No description provided for @gameSettingsSubtitle.
  ///
  /// In pt, this message translates to:
  /// **'Sobrescreve o global só para este jogo.'**
  String get gameSettingsSubtitle;

  /// No description provided for @gameSettingsGlobal.
  ///
  /// In pt, this message translates to:
  /// **'Global'**
  String get gameSettingsGlobal;

  /// No description provided for @gameSettingsOverrideTouch.
  ///
  /// In pt, this message translates to:
  /// **'Escala só deste jogo'**
  String get gameSettingsOverrideTouch;

  /// No description provided for @gameSettingsOverrideTouchSummary.
  ///
  /// In pt, this message translates to:
  /// **'Quando desligado, usa a escala global.'**
  String get gameSettingsOverrideTouchSummary;

  /// No description provided for @gameSettingsEffective.
  ///
  /// In pt, this message translates to:
  /// **'Efetivo: CPU {cpu} · {fps} · {resolution}'**
  String gameSettingsEffective(String cpu, String fps, String resolution);

  /// No description provided for @gameSettingsReset.
  ///
  /// In pt, this message translates to:
  /// **'Usar só o global'**
  String get gameSettingsReset;

  /// No description provided for @gameSettingsResetConfirmTitle.
  ///
  /// In pt, this message translates to:
  /// **'Redefinir os ajustes deste jogo?'**
  String get gameSettingsResetConfirmTitle;

  /// No description provided for @gameSettingsResetConfirmBody.
  ///
  /// In pt, this message translates to:
  /// **'Os ajustes deste jogo voltam a seguir o global. Os ajustes globais não mudam.'**
  String get gameSettingsResetConfirmBody;

  /// No description provided for @gameSettingsAutosave.
  ///
  /// In pt, this message translates to:
  /// **'Salvo automaticamente.'**
  String get gameSettingsAutosave;

  /// No description provided for @gameSettingsCmdline.
  ///
  /// In pt, this message translates to:
  /// **'Linha de comando'**
  String get gameSettingsCmdline;

  /// No description provided for @gameSettingsCmdlineSummary.
  ///
  /// In pt, this message translates to:
  /// **'Argumentos passados ao jogo na largada. Ex.: Antz Extreme Racing precisa de -C2. Vazio = nenhum.'**
  String get gameSettingsCmdlineSummary;

  /// No description provided for @gameSettingsCmdlineLabel.
  ///
  /// In pt, this message translates to:
  /// **'Argumentos'**
  String get gameSettingsCmdlineLabel;

  /// No description provided for @gameSettingsCmdlineHint.
  ///
  /// In pt, this message translates to:
  /// **'-C2'**
  String get gameSettingsCmdlineHint;

  /// No description provided for @gameSettingsExecutable.
  ///
  /// In pt, this message translates to:
  /// **'Executável'**
  String get gameSettingsExecutable;

  /// No description provided for @gameSettingsExecutableSummary.
  ///
  /// In pt, this message translates to:
  /// **'Qual .exe deste jogo vai rodar. A pasta tem mais de um executável — o padrão é o principal; toque para trocar.'**
  String get gameSettingsExecutableSummary;

  /// No description provided for @foldersTitle.
  ///
  /// In pt, this message translates to:
  /// **'Pastas'**
  String get foldersTitle;

  /// No description provided for @foldersSubtitle.
  ///
  /// In pt, this message translates to:
  /// **'A biblioteca lê a pasta escolhida via SAF, sem permissões amplas.'**
  String get foldersSubtitle;

  /// No description provided for @foldersCurrent.
  ///
  /// In pt, this message translates to:
  /// **'Pasta atual'**
  String get foldersCurrent;

  /// No description provided for @foldersNone.
  ///
  /// In pt, this message translates to:
  /// **'Nenhuma pasta escolhida'**
  String get foldersNone;

  /// No description provided for @foldersUnknown.
  ///
  /// In pt, this message translates to:
  /// **'pasta desconhecida'**
  String get foldersUnknown;

  /// No description provided for @foldersRoot.
  ///
  /// In pt, this message translates to:
  /// **'raiz'**
  String get foldersRoot;

  /// No description provided for @foldersRecent.
  ///
  /// In pt, this message translates to:
  /// **'Pastas recentes'**
  String get foldersRecent;

  /// No description provided for @foldersInUse.
  ///
  /// In pt, this message translates to:
  /// **'Em uso'**
  String get foldersInUse;

  /// No description provided for @foldersUse.
  ///
  /// In pt, this message translates to:
  /// **'Usar'**
  String get foldersUse;

  /// No description provided for @foldersHowto.
  ///
  /// In pt, this message translates to:
  /// **'Como funciona'**
  String get foldersHowto;

  /// No description provided for @foldersHowtoBody.
  ///
  /// In pt, this message translates to:
  /// **'O seletor de pastas do Android entrega uma árvore de documentos. O app guarda a URI e a permissão; nada é copiado nem enviado para fora do aparelho.'**
  String get foldersHowtoBody;

  /// No description provided for @foldersPermissionNote.
  ///
  /// In pt, this message translates to:
  /// **'Se a permissão for revogada pelo sistema, escolha a pasta novamente.'**
  String get foldersPermissionNote;

  /// No description provided for @foldersPermissionTitle.
  ///
  /// In pt, this message translates to:
  /// **'Acesso à pasta perdido'**
  String get foldersPermissionTitle;

  /// No description provided for @foldersPermissionBody.
  ///
  /// In pt, this message translates to:
  /// **'O Android revogou a permissão da pasta. Escolha outra vez para reanalisar a biblioteca.'**
  String get foldersPermissionBody;

  /// No description provided for @foldersGrantAccess.
  ///
  /// In pt, this message translates to:
  /// **'Conceder acesso aos arquivos'**
  String get foldersGrantAccess;

  /// No description provided for @controlsTitle.
  ///
  /// In pt, this message translates to:
  /// **'Controles'**
  String get controlsTitle;

  /// No description provided for @controlsSubtitle.
  ///
  /// In pt, this message translates to:
  /// **'Aparência e mapeamento dos controles na tela e do gamepad.'**
  String get controlsSubtitle;

  /// No description provided for @controlsPreview.
  ///
  /// In pt, this message translates to:
  /// **'Prévia'**
  String get controlsPreview;

  /// No description provided for @controlsLayout.
  ///
  /// In pt, this message translates to:
  /// **'Layout e toque'**
  String get controlsLayout;

  /// No description provided for @controlsGamepadNone.
  ///
  /// In pt, this message translates to:
  /// **'Nenhum gamepad conectado.'**
  String get controlsGamepadNone;

  /// No description provided for @controlsGamepadConnected.
  ///
  /// In pt, this message translates to:
  /// **'Conectado: {name}'**
  String controlsGamepadConnected(String name);

  /// No description provided for @controlsGamepadId.
  ///
  /// In pt, this message translates to:
  /// **'ID {id}'**
  String controlsGamepadId(int id);

  /// No description provided for @controlsGamepadOpen.
  ///
  /// In pt, this message translates to:
  /// **'Configurar controle físico'**
  String get controlsGamepadOpen;

  /// No description provided for @controlsGamepadOpenSummary.
  ///
  /// In pt, this message translates to:
  /// **'Detecção, controle ativo, mapeamento e teste de entrada.'**
  String get controlsGamepadOpenSummary;

  /// No description provided for @physicalGamepadTitle.
  ///
  /// In pt, this message translates to:
  /// **'Controle físico'**
  String get physicalGamepadTitle;

  /// No description provided for @physicalGamepadDevices.
  ///
  /// In pt, this message translates to:
  /// **'Controles detectados'**
  String get physicalGamepadDevices;

  /// No description provided for @physicalGamepadAuto.
  ///
  /// In pt, this message translates to:
  /// **'Automático (primeiro conectado)'**
  String get physicalGamepadAuto;

  /// No description provided for @physicalGamepadActive.
  ///
  /// In pt, this message translates to:
  /// **'Ativo'**
  String get physicalGamepadActive;

  /// No description provided for @physicalGamepadButtons.
  ///
  /// In pt, this message translates to:
  /// **'Botões'**
  String get physicalGamepadButtons;

  /// No description provided for @physicalGamepadAxes.
  ///
  /// In pt, this message translates to:
  /// **'Eixos'**
  String get physicalGamepadAxes;

  /// No description provided for @physicalGamepadUnbound.
  ///
  /// In pt, this message translates to:
  /// **'Não vinculado'**
  String get physicalGamepadUnbound;

  /// No description provided for @physicalGamepadListening.
  ///
  /// In pt, this message translates to:
  /// **'Aperte um botão do controle…'**
  String get physicalGamepadListening;

  /// No description provided for @physicalGamepadListeningAxis.
  ///
  /// In pt, this message translates to:
  /// **'Mova um eixo do controle…'**
  String get physicalGamepadListeningAxis;

  /// No description provided for @physicalGamepadReset.
  ///
  /// In pt, this message translates to:
  /// **'Restaurar padrão'**
  String get physicalGamepadReset;

  /// No description provided for @physicalGamepadTest.
  ///
  /// In pt, this message translates to:
  /// **'Teste de entrada'**
  String get physicalGamepadTest;

  /// No description provided for @physicalGamepadTestHint.
  ///
  /// In pt, this message translates to:
  /// **'Aperte um botão ou mova um eixo para ver aqui.'**
  String get physicalGamepadTestHint;

  /// No description provided for @physicalGamepadTestLast.
  ///
  /// In pt, this message translates to:
  /// **'Última entrada: {entry}'**
  String physicalGamepadTestLast(String entry);

  /// No description provided for @physicalGamepadTriggersNote.
  ///
  /// In pt, this message translates to:
  /// **'Os gatilhos analógicos (L2/R2) sempre vão para L/R; os botões de clique dos analógicos (L3/R3) não têm ação no jogo.'**
  String get physicalGamepadTriggersNote;

  /// No description provided for @physicalButtonDpadUp.
  ///
  /// In pt, this message translates to:
  /// **'D-pad para cima'**
  String get physicalButtonDpadUp;

  /// No description provided for @physicalButtonDpadDown.
  ///
  /// In pt, this message translates to:
  /// **'D-pad para baixo'**
  String get physicalButtonDpadDown;

  /// No description provided for @physicalButtonDpadLeft.
  ///
  /// In pt, this message translates to:
  /// **'D-pad para esquerda'**
  String get physicalButtonDpadLeft;

  /// No description provided for @physicalButtonDpadRight.
  ///
  /// In pt, this message translates to:
  /// **'D-pad para direita'**
  String get physicalButtonDpadRight;

  /// No description provided for @physicalButtonA.
  ///
  /// In pt, this message translates to:
  /// **'Botão A'**
  String get physicalButtonA;

  /// No description provided for @physicalButtonB.
  ///
  /// In pt, this message translates to:
  /// **'Botão B'**
  String get physicalButtonB;

  /// No description provided for @physicalButtonX.
  ///
  /// In pt, this message translates to:
  /// **'Botão X'**
  String get physicalButtonX;

  /// No description provided for @physicalButtonY.
  ///
  /// In pt, this message translates to:
  /// **'Botão Y'**
  String get physicalButtonY;

  /// No description provided for @physicalButtonShoulderL.
  ///
  /// In pt, this message translates to:
  /// **'Ombro esquerdo (L1)'**
  String get physicalButtonShoulderL;

  /// No description provided for @physicalButtonShoulderR.
  ///
  /// In pt, this message translates to:
  /// **'Ombro direito (R1)'**
  String get physicalButtonShoulderR;

  /// No description provided for @physicalButtonStart.
  ///
  /// In pt, this message translates to:
  /// **'Start'**
  String get physicalButtonStart;

  /// No description provided for @physicalButtonSelect.
  ///
  /// In pt, this message translates to:
  /// **'Select'**
  String get physicalButtonSelect;

  /// No description provided for @physicalStickLeft.
  ///
  /// In pt, this message translates to:
  /// **'Analógico esquerdo'**
  String get physicalStickLeft;

  /// No description provided for @physicalStickRight.
  ///
  /// In pt, this message translates to:
  /// **'Analógico direito'**
  String get physicalStickRight;

  /// No description provided for @physicalStickAxis.
  ///
  /// In pt, this message translates to:
  /// **'{stick} — eixo {axis}'**
  String physicalStickAxis(String stick, String axis);

  /// No description provided for @controlsNoteInput.
  ///
  /// In pt, this message translates to:
  /// **'A prévia é interativa e as preferências são reais.'**
  String get controlsNoteInput;

  /// No description provided for @controlsInputLimitation.
  ///
  /// In pt, this message translates to:
  /// **'Limitação atual: o backend Android de entrada ainda não encaminha os controles ao guest. O JNI recebe os eventos, mas o mapeamento para o jogo ainda está em desenvolvimento.'**
  String get controlsInputLimitation;

  /// No description provided for @profilesTitle.
  ///
  /// In pt, this message translates to:
  /// **'Perfis de controles'**
  String get profilesTitle;

  /// No description provided for @profilesSubtitle.
  ///
  /// In pt, this message translates to:
  /// **'Um perfil por jogo, como no Winlator. Toque num perfil para editar o layout.'**
  String get profilesSubtitle;

  /// No description provided for @profilesForGame.
  ///
  /// In pt, this message translates to:
  /// **'Para o jogo: {name}'**
  String profilesForGame(String name);

  /// No description provided for @profilesGlobalScope.
  ///
  /// In pt, this message translates to:
  /// **'Sem jogo selecionado: a escolha vale como global.'**
  String get profilesGlobalScope;

  /// No description provided for @profilesCreate.
  ///
  /// In pt, this message translates to:
  /// **'Criar perfil'**
  String get profilesCreate;

  /// No description provided for @profilesCreateTitle.
  ///
  /// In pt, this message translates to:
  /// **'Novo perfil'**
  String get profilesCreateTitle;

  /// No description provided for @profilesNameLabel.
  ///
  /// In pt, this message translates to:
  /// **'Nome'**
  String get profilesNameLabel;

  /// No description provided for @profilesNameHint.
  ///
  /// In pt, this message translates to:
  /// **'Ex.: Madagascar — plataforma'**
  String get profilesNameHint;

  /// No description provided for @profilesModeLabel.
  ///
  /// In pt, this message translates to:
  /// **'Modo'**
  String get profilesModeLabel;

  /// No description provided for @profilesFromLabel.
  ///
  /// In pt, this message translates to:
  /// **'A partir de'**
  String get profilesFromLabel;

  /// No description provided for @profilesFromDefault.
  ///
  /// In pt, this message translates to:
  /// **'Padrão (overlay como hoje)'**
  String get profilesFromDefault;

  /// No description provided for @profilesEmptyTitle.
  ///
  /// In pt, this message translates to:
  /// **'Só o perfil Padrão por enquanto'**
  String get profilesEmptyTitle;

  /// No description provided for @profilesEmptyBody.
  ///
  /// In pt, this message translates to:
  /// **'Crie um perfil para este jogo — ou duplique o Padrão e ajuste o layout sem perder o original.'**
  String get profilesEmptyBody;

  /// No description provided for @profilesElements.
  ///
  /// In pt, this message translates to:
  /// **'{n, plural, one{{n} elemento} other{{n} elementos}}'**
  String profilesElements(int n);

  /// No description provided for @profilesActiveGame.
  ///
  /// In pt, this message translates to:
  /// **'Ativo neste jogo'**
  String get profilesActiveGame;

  /// No description provided for @profilesActiveGlobal.
  ///
  /// In pt, this message translates to:
  /// **'Ativo (global)'**
  String get profilesActiveGlobal;

  /// No description provided for @profilesDefaultBadge.
  ///
  /// In pt, this message translates to:
  /// **'Padrão'**
  String get profilesDefaultBadge;

  /// No description provided for @profilesUseForGame.
  ///
  /// In pt, this message translates to:
  /// **'Usar neste jogo'**
  String get profilesUseForGame;

  /// No description provided for @profilesUseGlobalForMode.
  ///
  /// In pt, this message translates to:
  /// **'Usar como global ({mode})'**
  String profilesUseGlobalForMode(String mode);

  /// No description provided for @profilesClearGame.
  ///
  /// In pt, this message translates to:
  /// **'Voltar ao global neste jogo'**
  String get profilesClearGame;

  /// No description provided for @profilesEdit.
  ///
  /// In pt, this message translates to:
  /// **'Editar layout'**
  String get profilesEdit;

  /// No description provided for @profilesDuplicate.
  ///
  /// In pt, this message translates to:
  /// **'Duplicar'**
  String get profilesDuplicate;

  /// No description provided for @profilesRename.
  ///
  /// In pt, this message translates to:
  /// **'Renomear'**
  String get profilesRename;

  /// No description provided for @profilesRenameTitle.
  ///
  /// In pt, this message translates to:
  /// **'Renomear perfil'**
  String get profilesRenameTitle;

  /// No description provided for @profilesDelete.
  ///
  /// In pt, this message translates to:
  /// **'Apagar'**
  String get profilesDelete;

  /// No description provided for @profilesDeleteTitle.
  ///
  /// In pt, this message translates to:
  /// **'Apagar perfil?'**
  String get profilesDeleteTitle;

  /// No description provided for @profilesDeleteBody.
  ///
  /// In pt, this message translates to:
  /// **'O perfil {name} será apagado. Se ele era o ativo, o Padrão volta a valer.'**
  String profilesDeleteBody(String name);

  /// No description provided for @profilesImport.
  ///
  /// In pt, this message translates to:
  /// **'Importar'**
  String get profilesImport;

  /// No description provided for @profilesExport.
  ///
  /// In pt, this message translates to:
  /// **'Exportar'**
  String get profilesExport;

  /// No description provided for @profilesImported.
  ///
  /// In pt, this message translates to:
  /// **'Perfil importado.'**
  String get profilesImported;

  /// No description provided for @profilesImportError.
  ///
  /// In pt, this message translates to:
  /// **'Não consegui ler esse arquivo como perfil.'**
  String get profilesImportError;

  /// No description provided for @profilesExported.
  ///
  /// In pt, this message translates to:
  /// **'Perfil exportado.'**
  String get profilesExported;

  /// No description provided for @profilesExportError.
  ///
  /// In pt, this message translates to:
  /// **'Não consegui escrever o arquivo.'**
  String get profilesExportError;

  /// No description provided for @profilesModeGamepad.
  ///
  /// In pt, this message translates to:
  /// **'Gamepad'**
  String get profilesModeGamepad;

  /// No description provided for @profilesModeKeyboard.
  ///
  /// In pt, this message translates to:
  /// **'Teclado'**
  String get profilesModeKeyboard;

  /// No description provided for @profilesModeKeyboardAsGamepad.
  ///
  /// In pt, this message translates to:
  /// **'Teclado→Pad'**
  String get profilesModeKeyboardAsGamepad;

  /// No description provided for @savesTitle.
  ///
  /// In pt, this message translates to:
  /// **'Estados salvos'**
  String get savesTitle;

  /// No description provided for @savesUnavailableTitle.
  ///
  /// In pt, this message translates to:
  /// **'Ainda não disponível neste núcleo'**
  String get savesUnavailableTitle;

  /// No description provided for @savesUnavailableShort.
  ///
  /// In pt, this message translates to:
  /// **'Indisponível'**
  String get savesUnavailableShort;

  /// No description provided for @savesUnavailableBody.
  ///
  /// In pt, this message translates to:
  /// **'O crate emu-state é um esqueleto e o Machine ainda não serializa. Não existe botão de salvar que funcione hoje.'**
  String get savesUnavailableBody;

  /// No description provided for @savesWhyTitle.
  ///
  /// In pt, this message translates to:
  /// **'Por que não tem um botão?'**
  String get savesWhyTitle;

  /// No description provided for @savesWhyBody.
  ///
  /// In pt, this message translates to:
  /// **'Um botão que finge salvar seria pior do que a ausência. Quando o núcleo expuser snapshots, esta tela ganha a lista de estados e as ações de importar/exportar.'**
  String get savesWhyBody;

  /// No description provided for @gamePreparing.
  ///
  /// In pt, this message translates to:
  /// **'Preparando o jogo'**
  String get gamePreparing;

  /// No description provided for @gamePreparingBody.
  ///
  /// In pt, this message translates to:
  /// **'Entregando a superfície ao núcleo nativo e aplicando a configuração.'**
  String get gamePreparingBody;

  /// No description provided for @gamePaused.
  ///
  /// In pt, this message translates to:
  /// **'Pausado'**
  String get gamePaused;

  /// No description provided for @nameEntryOpen.
  ///
  /// In pt, this message translates to:
  /// **'Digitar nome no teclado'**
  String get nameEntryOpen;

  /// No description provided for @nameEntryTitle.
  ///
  /// In pt, this message translates to:
  /// **'Digitar no jogo'**
  String get nameEntryTitle;

  /// No description provided for @nameEntryLabel.
  ///
  /// In pt, this message translates to:
  /// **'Nome'**
  String get nameEntryLabel;

  /// No description provided for @nameEntryConfirmEnter.
  ///
  /// In pt, this message translates to:
  /// **'Confirmar com ENTER no final'**
  String get nameEntryConfirmEnter;

  /// No description provided for @nameEntrySend.
  ///
  /// In pt, this message translates to:
  /// **'Digitar'**
  String get nameEntrySend;

  /// No description provided for @nameEntryUnsupportedChars.
  ///
  /// In pt, this message translates to:
  /// **'Sem tecla correspondente — não serão digitados: {chars}'**
  String nameEntryUnsupportedChars(String chars);

  /// No description provided for @gameFinishedTitle.
  ///
  /// In pt, this message translates to:
  /// **'Jogo encerrado'**
  String get gameFinishedTitle;

  /// No description provided for @gameFinishedBody.
  ///
  /// In pt, this message translates to:
  /// **'O núcleo retornou. Volte para a biblioteca quando quiser.'**
  String get gameFinishedBody;

  /// No description provided for @gameNativeMissingTitle.
  ///
  /// In pt, this message translates to:
  /// **'Núcleo nativo ausente'**
  String get gameNativeMissingTitle;

  /// No description provided for @gameNativeMissingBody.
  ///
  /// In pt, this message translates to:
  /// **'Este APK não tem libemu.so. Compile pelo workflow android.yml, que empacota a biblioteca Rust.'**
  String get gameNativeMissingBody;

  /// No description provided for @overlayStats.
  ///
  /// In pt, this message translates to:
  /// **'Estatísticas'**
  String get overlayStats;

  /// No description provided for @overlayFpsFormat.
  ///
  /// In pt, this message translates to:
  /// **'FPS {n}'**
  String overlayFpsFormat(int n);

  /// No description provided for @overlayDetailFormat.
  ///
  /// In pt, this message translates to:
  /// **'inst {count} · {mode}'**
  String overlayDetailFormat(String count, String mode);

  /// No description provided for @statsModeJit.
  ///
  /// In pt, this message translates to:
  /// **'JIT'**
  String get statsModeJit;

  /// No description provided for @statsModeInterp.
  ///
  /// In pt, this message translates to:
  /// **'Interp'**
  String get statsModeInterp;

  /// No description provided for @errorGenericTitle.
  ///
  /// In pt, this message translates to:
  /// **'Algo deu errado'**
  String get errorGenericTitle;

  /// No description provided for @errorStartTitle.
  ///
  /// In pt, this message translates to:
  /// **'Falha ao iniciar o jogo'**
  String get errorStartTitle;

  /// No description provided for @errorStartBody.
  ///
  /// In pt, this message translates to:
  /// **'O núcleo não conseguiu carregar o .exe. Confira se a pasta contém o jogo e se o APK tem a biblioteca nativa.'**
  String get errorStartBody;

  /// No description provided for @errorFolderLostTitle.
  ///
  /// In pt, this message translates to:
  /// **'Pasta inacessível'**
  String get errorFolderLostTitle;

  /// No description provided for @errorFolderLostBody.
  ///
  /// In pt, this message translates to:
  /// **'A permissão da pasta foi perdida. Escolha a pasta novamente.'**
  String get errorFolderLostBody;

  /// No description provided for @aboutTitle.
  ///
  /// In pt, this message translates to:
  /// **'Sobre'**
  String get aboutTitle;

  /// No description provided for @aboutSubtitle.
  ///
  /// In pt, this message translates to:
  /// **'Versão, núcleo, licenças e logs'**
  String get aboutSubtitle;

  /// No description provided for @aboutOpen.
  ///
  /// In pt, this message translates to:
  /// **'Abrir'**
  String get aboutOpen;

  /// No description provided for @aboutBuild.
  ///
  /// In pt, this message translates to:
  /// **'Build'**
  String get aboutBuild;

  /// No description provided for @aboutVersion.
  ///
  /// In pt, this message translates to:
  /// **'Versão {version}'**
  String aboutVersion(String version);

  /// No description provided for @aboutNative.
  ///
  /// In pt, this message translates to:
  /// **'Núcleo nativo'**
  String get aboutNative;

  /// No description provided for @aboutNativeMissing.
  ///
  /// In pt, this message translates to:
  /// **'Ausente neste APK'**
  String get aboutNativeMissing;

  /// No description provided for @aboutNativeSummary.
  ///
  /// In pt, this message translates to:
  /// **'libemu.so (Rust) via JNI'**
  String get aboutNativeSummary;

  /// No description provided for @aboutAbis.
  ///
  /// In pt, this message translates to:
  /// **'ABIs do aparelho'**
  String get aboutAbis;

  /// No description provided for @aboutDevice.
  ///
  /// In pt, this message translates to:
  /// **'{make} {model}'**
  String aboutDevice(String make, String model);

  /// No description provided for @aboutAndroid.
  ///
  /// In pt, this message translates to:
  /// **'Android'**
  String get aboutAndroid;

  /// No description provided for @aboutCoreCaps.
  ///
  /// In pt, this message translates to:
  /// **'O que o núcleo faz hoje'**
  String get aboutCoreCaps;

  /// No description provided for @aboutCoreCapsBody.
  ///
  /// In pt, this message translates to:
  /// **'JIT/interpretador, resolução interna, contador de instruções e limitação do laço. O backend Android de GPU e input ainda está em desenvolvimento.'**
  String get aboutCoreCapsBody;

  /// No description provided for @aboutLimitationsBody.
  ///
  /// In pt, this message translates to:
  /// **'Limitações: sem apresentação de vídeo Android, sem save states, áudio mudo e entrada do guest ainda não encaminhada. Nenhuma opção falsa é mostrada como funcional.'**
  String get aboutLimitationsBody;

  /// No description provided for @aboutLicenses.
  ///
  /// In pt, this message translates to:
  /// **'Licenças'**
  String get aboutLicenses;

  /// No description provided for @aboutLicensesBody.
  ///
  /// In pt, this message translates to:
  /// **'Interface em Flutter (BSD-3). Kotlin: Apache-2.0. Rust e crates: MIT/Apache-2.0. Instrument Sans: SIL OFL 1.1. O jogo do usuário não é incluído nem distribuído.'**
  String get aboutLicensesBody;

  /// No description provided for @aboutLogs.
  ///
  /// In pt, this message translates to:
  /// **'Logs da sessão'**
  String get aboutLogs;

  /// No description provided for @aboutLogsSummary.
  ///
  /// In pt, this message translates to:
  /// **'Exporte ou copie o diário desta sessão.'**
  String get aboutLogsSummary;

  /// No description provided for @aboutLogsEmpty.
  ///
  /// In pt, this message translates to:
  /// **'Nenhum evento registrado ainda.'**
  String get aboutLogsEmpty;

  /// No description provided for @aboutExportLogs.
  ///
  /// In pt, this message translates to:
  /// **'Exportar'**
  String get aboutExportLogs;

  /// No description provided for @aboutCopyLogs.
  ///
  /// In pt, this message translates to:
  /// **'Copiar'**
  String get aboutCopyLogs;

  /// No description provided for @aboutExportSuccess.
  ///
  /// In pt, this message translates to:
  /// **'Log exportado.'**
  String get aboutExportSuccess;

  /// No description provided for @aboutExportError.
  ///
  /// In pt, this message translates to:
  /// **'Não foi possível exportar o log.'**
  String get aboutExportError;

  /// No description provided for @aboutCopySuccess.
  ///
  /// In pt, this message translates to:
  /// **'Log copiado.'**
  String get aboutCopySuccess;

  /// No description provided for @aboutCopyError.
  ///
  /// In pt, this message translates to:
  /// **'Não foi possível copiar o log.'**
  String get aboutCopyError;

  /// No description provided for @aboutSource.
  ///
  /// In pt, this message translates to:
  /// **'Código-fonte'**
  String get aboutSource;

  /// No description provided for @aboutSourceBody.
  ///
  /// In pt, this message translates to:
  /// **'O projeto é desenvolvido em Rust (núcleo), Kotlin (ponte e domínio Android) e Flutter/Dart (interface).'**
  String get aboutSourceBody;

  /// No description provided for @aboutPrivacyTitle.
  ///
  /// In pt, this message translates to:
  /// **'Privacidade'**
  String get aboutPrivacyTitle;

  /// No description provided for @aboutPrivacyBody.
  ///
  /// In pt, this message translates to:
  /// **'A pasta do jogo é lida localmente via SAF. O app não envia arquivos do jogo nem logs para servidores.'**
  String get aboutPrivacyBody;

  /// No description provided for @controlDpadUp.
  ///
  /// In pt, this message translates to:
  /// **'Direcional para cima'**
  String get controlDpadUp;

  /// No description provided for @controlDpadDown.
  ///
  /// In pt, this message translates to:
  /// **'Direcional para baixo'**
  String get controlDpadDown;

  /// No description provided for @controlDpadLeft.
  ///
  /// In pt, this message translates to:
  /// **'Direcional para a esquerda'**
  String get controlDpadLeft;

  /// No description provided for @controlDpadRight.
  ///
  /// In pt, this message translates to:
  /// **'Direcional para a direita'**
  String get controlDpadRight;

  /// No description provided for @controlButtonA.
  ///
  /// In pt, this message translates to:
  /// **'Botão A'**
  String get controlButtonA;

  /// No description provided for @controlButtonB.
  ///
  /// In pt, this message translates to:
  /// **'Botão B'**
  String get controlButtonB;

  /// No description provided for @controlButtonX.
  ///
  /// In pt, this message translates to:
  /// **'Botão X'**
  String get controlButtonX;

  /// No description provided for @controlButtonY.
  ///
  /// In pt, this message translates to:
  /// **'Botão Y'**
  String get controlButtonY;

  /// No description provided for @controlShoulderL.
  ///
  /// In pt, this message translates to:
  /// **'Gatilho L'**
  String get controlShoulderL;

  /// No description provided for @controlShoulderR.
  ///
  /// In pt, this message translates to:
  /// **'Gatilho R'**
  String get controlShoulderR;

  /// No description provided for @controlStart.
  ///
  /// In pt, this message translates to:
  /// **'Iniciar'**
  String get controlStart;

  /// No description provided for @controlSelect.
  ///
  /// In pt, this message translates to:
  /// **'Selecionar'**
  String get controlSelect;

  /// No description provided for @controlKeyButton.
  ///
  /// In pt, this message translates to:
  /// **'Tecla {label}'**
  String controlKeyButton(String label);

  /// No description provided for @controlStickLeft.
  ///
  /// In pt, this message translates to:
  /// **'Analógico esquerdo'**
  String get controlStickLeft;

  /// No description provided for @controlStickRight.
  ///
  /// In pt, this message translates to:
  /// **'Analógico direito'**
  String get controlStickRight;

  /// No description provided for @settingsDiagnostic.
  ///
  /// In pt, this message translates to:
  /// **'Diagnóstico do núcleo'**
  String get settingsDiagnostic;

  /// No description provided for @settingsDiagnosticSummary.
  ///
  /// In pt, this message translates to:
  /// **'Lê de volta as configurações que o JNI aceitou.'**
  String get settingsDiagnosticSummary;

  /// No description provided for @settingsDiagnosticTitle.
  ///
  /// In pt, this message translates to:
  /// **'Ponte JNI'**
  String get settingsDiagnosticTitle;

  /// No description provided for @settingsDiagnosticUnavailable.
  ///
  /// In pt, this message translates to:
  /// **'libemu.so não está carregada neste APK.'**
  String get settingsDiagnosticUnavailable;

  /// No description provided for @settingsDiagnosticResult.
  ///
  /// In pt, this message translates to:
  /// **'versão: {version}\ncpu pedido: {req}\ncpu efetivo: {eff}\ndisplay: {w} x {h}\nfps: {fps}\nJIT suportado: {jit}'**
  String settingsDiagnosticResult(
    String version,
    int req,
    int eff,
    int w,
    int h,
    int fps,
    String jit,
  );

  /// No description provided for @settingsDiagnosticError.
  ///
  /// In pt, this message translates to:
  /// **'Falha ao ler o núcleo: {error}'**
  String settingsDiagnosticError(String error);
}

class _AppLocDelegate extends LocalizationsDelegate<AppLoc> {
  const _AppLocDelegate();

  @override
  Future<AppLoc> load(Locale locale) {
    return SynchronousFuture<AppLoc>(lookupAppLoc(locale));
  }

  @override
  bool isSupported(Locale locale) =>
      <String>['en', 'pt'].contains(locale.languageCode);

  @override
  bool shouldReload(_AppLocDelegate old) => false;
}

AppLoc lookupAppLoc(Locale locale) {
  // Lookup logic when only language code is specified.
  switch (locale.languageCode) {
    case 'en':
      return AppLocEn();
    case 'pt':
      return AppLocPt();
  }

  throw FlutterError(
    'AppLoc.delegate failed to load unsupported locale "$locale". This is likely '
    'an issue with the localizations generation tool. Please file an issue '
    'on GitHub with a reproducible sample app and the gen-l10n configuration '
    'that was used.',
  );
}
