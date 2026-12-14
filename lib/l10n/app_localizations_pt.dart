// ignore: unused_import
import 'package:intl/intl.dart' as intl;

import 'app_localizations.dart';

// ignore_for_file: type=lint

/// The translations for Portuguese (`pt`).
class AppLocPt extends AppLoc {
  AppLocPt([String locale = 'pt']) : super(locale);

  @override
  String get appTagline => 'Emulador de Direct3D 8 para Android';

  @override
  String get navLibrary => 'Biblioteca';

  @override
  String get navSettings => 'Configurações';

  @override
  String get actionBack => 'Voltar';

  @override
  String get actionCancel => 'Cancelar';

  @override
  String get actionChangeFolder => 'Trocar pasta';

  @override
  String get actionChooseFolder => 'Escolher pasta';

  @override
  String get actionClear => 'Limpar';

  @override
  String get actionClose => 'Fechar';

  @override
  String get actionContinue => 'Continuar';

  @override
  String get actionDelete => 'Excluir';

  @override
  String get actionDiscard => 'Descartar';

  @override
  String get actionDone => 'Concluir';

  @override
  String get actionMore => 'Mais ações';

  @override
  String get actionQuitGame => 'Sair';

  @override
  String get actionRescan => 'Reanalisar';

  @override
  String get actionReset => 'Restaurar';

  @override
  String get actionResume => 'Retomar';

  @override
  String get actionRetry => 'Tentar de novo';

  @override
  String get actionSave => 'Salvar';

  @override
  String get actionSkip => 'Pular';

  @override
  String get actionTest => 'Testar';

  @override
  String get onboardingWelcomeTitle => 'Seu jogo, no seu ritmo';

  @override
  String get onboardingWelcomeBody =>
      'Uma biblioteca pensada para o celular, com ajustes que realmente chegam ao núcleo de emulação.';

  @override
  String onboardingPageIndicator(int n, int total) {
    return 'Página $n de $total';
  }

  @override
  String get onboardingFeatureLibrary => 'Biblioteca de verdade';

  @override
  String get onboardingFeatureLibraryBody =>
      'Varre a pasta escolhida, encontra os .exe e usa capas locais quando existem.';

  @override
  String get onboardingFeatureReal => 'Sem configuração placebo';

  @override
  String get onboardingFeatureRealBody =>
      'Só aparece o que o núcleo suporta; o que ainda não existe é dito com clareza.';

  @override
  String get onboardingFolderTitle => 'Onde estão os jogos?';

  @override
  String get onboardingFolderBody =>
      'Escolha a pasta que contém o .exe do jogo e os arquivos de dados. O acesso é feito pelo seletor de pastas do Android.';

  @override
  String get onboardingFolderSelectedLabel => 'Pasta escolhida';

  @override
  String get onboardingNoFolder => 'Nenhuma pasta escolhida ainda';

  @override
  String get onboardingFolderHint =>
      'A permissão é durável: o app continua lendo a pasta depois de reiniciar.';

  @override
  String get onboardingPermissionAllFiles =>
      'Para jogar, o app precisa de acesso a todos os arquivos — ele pede essa permissão ao escolher a pasta.';

  @override
  String get onboardingThemeTitle => 'Do seu jeito';

  @override
  String get onboardingThemeBody =>
      'Escolha o tema agora; você pode mudar quando quiser nas configurações.';

  @override
  String get onboardingFinish => 'Começar a usar';

  @override
  String get libraryTitle => 'Meus jogos';

  @override
  String get librarySubtitle => 'Toque num jogo para ver os detalhes.';

  @override
  String get libraryScanning => 'Procurando jogos…';

  @override
  String get libraryScanningHint =>
      'Varrendo a pasta escolhida em segundo plano.';

  @override
  String get librarySearchHint => 'Buscar jogos';

  @override
  String get libraryRecent => 'Jogados recentemente';

  @override
  String get libraryEmptyTitle => 'Sua biblioteca está vazia';

  @override
  String get libraryEmptyBody =>
      'Escolha a pasta que contém o .exe do jogo para começar.';

  @override
  String libraryEmptyFolder(String folder) {
    return 'Nenhum .exe encontrado em $folder.';
  }

  @override
  String get libraryNoResultsTitle => 'Nada encontrado';

  @override
  String get libraryNoResultsBody =>
      'Tente outro nome, limpe os filtros ou reanalisar a pasta.';

  @override
  String get libraryErrorTitle => 'Não foi possível ler a pasta';

  @override
  String get libraryErrorBody =>
      'A permissão pode ter sido revogada. Escolha a pasta outra vez.';

  @override
  String get libraryAddFolder => 'Adicionar pasta';

  @override
  String get filterAll => 'Todos';

  @override
  String get filterFavorites => 'Favoritos';

  @override
  String get sortName => 'Nome';

  @override
  String get sortRecent => 'Recentes';

  @override
  String libraryCount(int n) {
    String _temp0 = intl.Intl.pluralLogic(
      n,
      locale: localeName,
      other: '$n jogos',
      one: '$n jogo',
    );
    return '$_temp0';
  }

  @override
  String get installSectionTitle => 'Para instalar';

  @override
  String get installButton => 'Instalar';

  @override
  String get installKindZip => 'Arquivo ZIP';

  @override
  String get installKindCd => 'Imagem de CD (BIN/CUE)';

  @override
  String get installKindIso => 'Imagem ISO';

  @override
  String installCalculatingTitle(String name) {
    return 'Preparando $name…';
  }

  @override
  String get installCalculating =>
      'Calculando o tamanho do jogo e o espaço necessário…';

  @override
  String installConfirmTitle(String name) {
    return 'Instalar $name?';
  }

  @override
  String installConfirmBody(
    String name,
    String needs,
    String free,
    String folder,
  ) {
    return 'Vai extrair $name para a pasta de jogos (pasta “$folder”). Precisa de $needs livres no celular (tem $free).';
  }

  @override
  String get installKeepSource => 'Manter o arquivo original';

  @override
  String installProgressTitle(String name) {
    return 'Instalando $name';
  }

  @override
  String get installPhaseZip => 'Extraindo o arquivo ZIP…';

  @override
  String get installPhaseCd => 'Extraindo a imagem de CD…';

  @override
  String get installPhaseCab => 'Extraindo os arquivos do jogo…';

  @override
  String get installPhaseFinishing => 'Finalizando…';

  @override
  String installProgressBytes(String done, String total) {
    return '$done de $total';
  }

  @override
  String get installProgressFiles => 'arquivos';

  @override
  String installDone(String name) {
    return '$name instalado';
  }

  @override
  String get installFailedTitle => 'A instalação falhou';

  @override
  String get convertTitle => 'Converter para ISO';

  @override
  String get convertButton => 'Converter para ISO';

  @override
  String convertSourceDetected(String source) {
    return 'Detectado: $source';
  }

  @override
  String get convertNameLabel => 'Nome do jogo';

  @override
  String get convertNameHint =>
      'O nome vai dentro do ISO e aparece na biblioteca.';

  @override
  String get convertCoverLabel => 'Capa';

  @override
  String get convertCoverChoose => 'Escolher capa';

  @override
  String get convertCoverRemove => 'Remover capa';

  @override
  String get convertCoverResizing => 'Preparando a capa…';

  @override
  String get convertCoverHint =>
      'A capa vai dentro do ISO e aparece na biblioteca mesmo depois de limpar os dados do app.';

  @override
  String get convertOutputLabel => 'Arquivo de saída';

  @override
  String convertRunningTitle(String name) {
    return 'Convertendo $name';
  }

  @override
  String get convertPhaseReading => 'Lendo a imagem de CD…';

  @override
  String get convertPhaseWriting => 'Escrevendo o ISO…';

  @override
  String convertDone(String name) {
    return '$name convertido';
  }

  @override
  String get convertFailedTitle => 'A conversão falhou';

  @override
  String get convertBackToLibrary => 'Voltar para a biblioteca';

  @override
  String get convertCancelConfirmTitle => 'Cancelar a conversão?';

  @override
  String get convertCancelConfirmBody =>
      'O arquivo parcial será apagado e a conversão terá que recomeçar do início.';

  @override
  String get convertCancelAction => 'Cancelar conversão';

  @override
  String get convertDiscardConfirmTitle => 'Descartar as alterações?';

  @override
  String get convertDiscardConfirmBody =>
      'O nome e a capa escolhidos serão perdidos.';

  @override
  String get detailsTitle => 'Detalhes';

  @override
  String get detailsNoGameBody =>
      'Nenhum jogo foi selecionado. Volte para a biblioteca e toque num jogo.';

  @override
  String get detailsSubtitle => 'Informações e configurações do jogo';

  @override
  String get detailsQuickSettings => 'Configuração efetiva';

  @override
  String get detailsPerGame => 'Configurações por jogo';

  @override
  String get detailsAboutGame => 'Sobre o jogo';

  @override
  String get detailsFile => 'Arquivo';

  @override
  String get detailsFolder => 'Pasta';

  @override
  String get detailsFolderSummary => 'Gerenciar pastas';

  @override
  String get detailsApplyHint =>
      'CPU e resolução valem no próximo início. O limite do laço pode ser alterado na hora.';

  @override
  String get gamePlay => 'Jogar';

  @override
  String get gameFavorite => 'Favoritar';

  @override
  String get gameUnfavorite => 'Remover dos favoritos';

  @override
  String get gameSettings => 'Configurações do jogo';

  @override
  String get gameFolder => 'Pasta do jogo';

  @override
  String get gameSaveStates => 'Estados salvos';

  @override
  String get gameGlobal => 'Padrão global';

  @override
  String get gameOverrideActive => 'Override ativo';

  @override
  String get drawerOpenMenu => 'Abrir menu do jogo';

  @override
  String get drawerCategoryGame => 'Jogo';

  @override
  String get drawerRestartGame => 'Reiniciar';

  @override
  String get drawerCategoryPerformance => 'Desempenho';

  @override
  String get drawerCategoryControls => 'Controles';

  @override
  String get drawerCategoryVideo => 'Vídeo';

  @override
  String get drawerCategorySystem => 'Sistema';

  @override
  String get drawerControlMode => 'Modo de controle';

  @override
  String get drawerControlGamepad => 'Gamepad';

  @override
  String get drawerControlKeyboard => 'Teclado';

  @override
  String get drawerControlKeyboardAsGamepad => 'Teclado→Pad';

  @override
  String get drawerControlTouchMouse => 'Mouse';

  @override
  String get touchMouseSectionSummary =>
      'Mouse por toque: mover o dedo move o cursor; toque curto clica, dois dedos clicam com o direito, toque duplo e segurar arrasta, dois dedos arrastando rola a página.';

  @override
  String get touchMouseModeTrackpad => 'Trackpad';

  @override
  String get touchMouseModeAbsolute => 'Absoluto';

  @override
  String get touchMouseSensitivity => 'Sensibilidade';

  @override
  String get touchMouseAcceleration => 'Aceleração';

  @override
  String get touchMouseAccelerationOff => 'Desligada';

  @override
  String get touchMouseButtons => 'Botões na tela';

  @override
  String get touchMouseButtonsSummary =>
      'Botões esquerdo/direito nos cantos inferiores para segurar (arrastar com botão, menus que exigem botão solto).';

  @override
  String get touchMouseDrawerNote =>
      'O overlay de gamepad some neste modo — a tela inteira é a superfície do mouse. O gamepad físico continua funcionando.';

  @override
  String get touchMouseLeftButton => 'Esq';

  @override
  String get touchMouseRightButton => 'Dir';

  @override
  String get drawerKeyboardAsGamepadNote =>
      'As teclas do teclado funcionam como botões do gamepad (para jogos que só leem gamepad): WASD = analógico esquerdo, setas = D-pad, I/J/K/L = Y/X/A/B, Q/E = LB/RB, ENTER = Start, ESC = Select. O analógico é digital (tecla apertada = tudo ou nada).';

  @override
  String get drawerControlModeSummary =>
      'Vale ao vivo: o overlay troca sem reiniciar o jogo.';

  @override
  String get drawerStickKeys => 'Analógico esquerdo';

  @override
  String get drawerStickKeysSummary =>
      'Quando mapeado, o analógico esquerdo dispara teclas em vez de mandar o eixo. Diagonais pressionam duas teclas.';

  @override
  String get drawerStickOff => 'Desligado';

  @override
  String get drawerStickWasd => 'WASD';

  @override
  String get drawerStickArrows => 'Setas';

  @override
  String get drawerKeyboardNote =>
      'As teclas vão para o teclado DirectInput do jogo — funcionam nos jogos que leem o teclado (WASD, setas, atalhos).';

  @override
  String get drawerVideoResolutionNote => 'A resolução fica em Desempenho.';

  @override
  String get drawerMoveLabel => 'Mover';

  @override
  String get drawerMoveUp => 'Mover para cima';

  @override
  String get drawerMoveDown => 'Mover para baixo';

  @override
  String get drawerMoveLeft => 'Mover para a esquerda';

  @override
  String get drawerMoveRight => 'Mover para a direita';

  @override
  String drawerPosition(int h, int v) {
    return 'Posição: $h% horizontal, $v% vertical';
  }

  @override
  String get controlEditorAdd => 'Adicionar controle';

  @override
  String get controlEditorHint =>
      'Arraste para mover (encaixa na grade); toque num controle para editar.';

  @override
  String get controlEditorGridShow => 'Mostrar grade';

  @override
  String get controlEditorGridHide => 'Ocultar grade';

  @override
  String get controlEditorResetTitle => 'Restaurar padrão?';

  @override
  String get controlEditorResetText =>
      'Os controles deste perfil voltam ao padrão.';

  @override
  String get controlTypeButton => 'Botão';

  @override
  String get controlTypeStick => 'Analógico';

  @override
  String get controlTypeDpad => 'D-pad';

  @override
  String get controlElementAppearance => 'Aparência';

  @override
  String get controlElementType => 'Tipo';

  @override
  String get controlElementTypeLocked => 'O tipo não muda depois de criado.';

  @override
  String get controlElementShape => 'Forma';

  @override
  String get controlShapeCircle => 'Círculo';

  @override
  String get controlShapeRoundRect => 'Retângulo arredondado';

  @override
  String get controlElementScale => 'Escala';

  @override
  String controlElementScaleValue(int v) {
    return 'Escala: $v%';
  }

  @override
  String get controlElementOpacity => 'Opacidade';

  @override
  String controlElementOpacityValue(int v) {
    return 'Opacidade: $v%';
  }

  @override
  String get controlElementBehavior => 'Comportamento';

  @override
  String get controlElementLabel => 'Rótulo';

  @override
  String get controlElementToggle => 'Alternar';

  @override
  String get controlElementToggleSummary =>
      'Ligado, tocar alterna o estado. Desligado, o botão só vale enquanto segurado.';

  @override
  String get controlElementVisible => 'Visível';

  @override
  String get controlElementVisibleSummary =>
      'Desligado, o controle some do overlay.';

  @override
  String get controlElementPosition => 'Posição';

  @override
  String get controlElementBindings => 'Ligações';

  @override
  String get controlElementNoBindings =>
      'Nenhuma ligação — capture uma tecla ou um botão do gamepad.';

  @override
  String get controlElementCapture => 'Capturar ligação';

  @override
  String get controlElementListening =>
      'Pressione uma tecla ou um botão do gamepad…';

  @override
  String get controlElementBindingUnknown =>
      'Tecla não reconhecida — tente outra.';

  @override
  String get controlElementBindingKeyboard => 'Teclado';

  @override
  String get controlElementBindingGamepad => 'Gamepad';

  @override
  String controlElementBindingClear(String label) {
    return 'Remover ligação $label';
  }

  @override
  String get controlElementDelete => 'Excluir controle';

  @override
  String get controlElementDeleteTitle => 'Excluir este controle?';

  @override
  String controlElementDeleteText(String label) {
    return 'O controle $label será removido do perfil.';
  }

  @override
  String get controlElementDiscardTitle => 'Descartar alterações?';

  @override
  String get controlElementDiscardText =>
      'As alterações não salvas serão perdidas.';

  @override
  String get controlElementHidden => 'Oculto';

  @override
  String get settingsTitle => 'Configurações';

  @override
  String get settingsSubtitle => 'Ajustes globais do app e do núcleo';

  @override
  String get settingsAppearance => 'Aparência';

  @override
  String get settingsAppearanceSummary => 'Tema e idioma.';

  @override
  String get settingsTheme => 'Tema';

  @override
  String get settingsThemeSystem => 'Sistema';

  @override
  String get settingsThemeLight => 'Claro';

  @override
  String get settingsThemeDark => 'Escuro';

  @override
  String get settingsThemeAmoled => 'AMOLED';

  @override
  String get settingsPerformance => 'Desempenho';

  @override
  String get settingsPerformanceSummary => 'Modo de CPU e limite do laço.';

  @override
  String get settingsCpuMode => 'Modo de CPU';

  @override
  String get settingsCpuSummary =>
      'Recompilador JIT x86→AArch64 ou interpretador.';

  @override
  String get settingsCpuSummaryShort => 'Recompilador ou interpretador.';

  @override
  String get settingsCpuJit => 'Recompilador JIT';

  @override
  String get settingsCpuInterp => 'Interpretador';

  @override
  String get settingsCpuNotMeasured =>
      'O modo efetivo aparece depois do primeiro início do jogo.';

  @override
  String settingsCpuEffective(String mode) {
    return 'No último início o núcleo aceitou: $mode.';
  }

  @override
  String get settingsCpuJitUnsupported =>
      'Este aparelho não permite executar memória gerada; o JIT cai no interpretador automaticamente.';

  @override
  String get settingsCpuLiveHint =>
      'Trocar com o jogo aberto vale para o próximo início; o modo efetivo aparece no overlay.';

  @override
  String get settingsFpsLimit => 'Limite do laço';

  @override
  String get settingsFpsSummary =>
      'Controla a taxa do laço de emulação. Não é FPS de vídeo: a apresentação Android ainda não existe.';

  @override
  String get settingsFpsSummaryShort => 'Taxa do laço de emulação.';

  @override
  String get settingsFpsNote =>
      '0 = sem limite. O núcleo lê o valor de volta e o aplica no loop.';

  @override
  String get settingsFpsUnlimited => 'Ilimitado';

  @override
  String settingsFpsValue(int n) {
    return '$n fps';
  }

  @override
  String get settingsVideo => 'Vídeo';

  @override
  String get settingsVideoSummary => 'Resolução interna do Direct3D 8.';

  @override
  String get settingsResolution => 'Resolução interna';

  @override
  String get settingsResolutionSummary => 'Backbuffer entregue ao Direct3D 8.';

  @override
  String get settingsResolutionSummaryShort => 'Backbuffer interno do D3D8.';

  @override
  String get settingsResolutionNative => 'Nativa';

  @override
  String get settingsResolutionNote =>
      'Aplica ao reiniciar. “Nativa” usa o tamanho real da superfície.';

  @override
  String get settingsDriver => 'Driver Vulkan (Turnip)';

  @override
  String get settingsDriverSummary =>
      'Driver Mesa Turnip personalizado, no formato de pacote AdrenoTools (.zip).';

  @override
  String get settingsDriverSystem => 'Driver do sistema';

  @override
  String get settingsDriverChoose => 'Escolher driver (.zip)';

  @override
  String get settingsDriverRemove => 'Remover';

  @override
  String get settingsDriverNote =>
      'O driver é extraído para o armazenamento do app e passa a valer no próximo início do jogo. Se o carregamento falhar, o jogo volta ao driver do sistema e o motivo aparece no Log.';

  @override
  String get settingsDriverMissing =>
      'O arquivo do driver selecionado não foi encontrado (foi apagado?). Escolha o pacote novamente.';

  @override
  String settingsDriverError(String error) {
    return 'Falha ao instalar o driver: $error';
  }

  @override
  String get settingsControls => 'Controles';

  @override
  String get settingsControlsEnabled => 'Controles na tela';

  @override
  String get settingsControlsEnabledSummary =>
      'Mostra D-pad e botões durante o jogo.';

  @override
  String get settingsTouchOpacity => 'Opacidade dos controles';

  @override
  String get settingsTouchScale => 'Tamanho dos controles';

  @override
  String get settingsLeftHanded => 'Layout canhoto';

  @override
  String get settingsLeftHandedSummary =>
      'Troca o D-pad e os botões de face de lado.';

  @override
  String get settingsHaptics => 'Vibração ao tocar';

  @override
  String get settingsHapticsSummary => 'Feedback tátil nos controles touch.';

  @override
  String get settingsAnalogSticks => 'Analógicos';

  @override
  String get settingsAnalogSticksSummary =>
      'Mostra os dois analógicos virtuais durante o jogo.';

  @override
  String get settingsGamepad => 'Gamepad físico';

  @override
  String get settingsShowFps => 'Mostrar FPS e estatísticas';

  @override
  String get settingsShowFpsSummary =>
      'Chip com FPS, instruções e modo de CPU durante o jogo.';

  @override
  String get settingsSystem => 'Sistema';

  @override
  String get settingsSystemSummary => 'Pasta, idioma e sobre o app.';

  @override
  String get settingsLanguage => 'Idioma do app';

  @override
  String get settingsLanguageSummary => 'Idioma só deste app (Android 13+).';

  @override
  String get settingsLanguageSystem => 'Sistema';

  @override
  String get settingsAdvanced => 'Avançado';

  @override
  String get settingsAdvancedSummary =>
      'Restaurar padrões, logs e diagnóstico.';

  @override
  String get settingsApplyRestartHint =>
      'CPU e resolução são aplicadas quando o jogo iniciar de novo.';

  @override
  String get settingsRestoreDefaults => 'Restaurar preferências';

  @override
  String get settingsRestoreSummary =>
      'Volta tema, CPU, vídeo, controles e overrides aos padrões. Mantém pasta, favoritos e recentes.';

  @override
  String get settingsRestoreConfirmTitle => 'Restaurar padrões?';

  @override
  String get settingsRestoreConfirmBody =>
      'As preferências de comportamento voltam ao padrão. A pasta, os favoritos e os jogos recentes são preservados.';

  @override
  String get gameSettingsTitle => 'Configurações do jogo';

  @override
  String get gameSettingsSubtitle => 'Sobrescreve o global só para este jogo.';

  @override
  String get gameSettingsGlobal => 'Global';

  @override
  String get gameSettingsOverrideTouch => 'Escala só deste jogo';

  @override
  String get gameSettingsOverrideTouchSummary =>
      'Quando desligado, usa a escala global.';

  @override
  String gameSettingsEffective(String cpu, String fps, String resolution) {
    return 'Efetivo: CPU $cpu · $fps · $resolution';
  }

  @override
  String get gameSettingsReset => 'Usar só o global';

  @override
  String get gameSettingsResetConfirmTitle =>
      'Redefinir os ajustes deste jogo?';

  @override
  String get gameSettingsResetConfirmBody =>
      'Os ajustes deste jogo voltam a seguir o global. Os ajustes globais não mudam.';

  @override
  String get gameSettingsAutosave => 'Salvo automaticamente.';

  @override
  String get gameSettingsCmdline => 'Linha de comando';

  @override
  String get gameSettingsCmdlineSummary =>
      'Argumentos passados ao jogo na largada. Ex.: Antz Extreme Racing precisa de -C2. Vazio = nenhum.';

  @override
  String get gameSettingsCmdlineLabel => 'Argumentos';

  @override
  String get gameSettingsCmdlineHint => '-C2';

  @override
  String get gameSettingsExecutable => 'Executável';

  @override
  String get gameSettingsExecutableSummary =>
      'Qual .exe deste jogo vai rodar. A pasta tem mais de um executável — o padrão é o principal; toque para trocar.';

  @override
  String get foldersTitle => 'Pastas';

  @override
  String get foldersSubtitle =>
      'A biblioteca lê a pasta escolhida via SAF, sem permissões amplas.';

  @override
  String get foldersCurrent => 'Pasta atual';

  @override
  String get foldersNone => 'Nenhuma pasta escolhida';

  @override
  String get foldersUnknown => 'pasta desconhecida';

  @override
  String get foldersRoot => 'raiz';

  @override
  String get foldersRecent => 'Pastas recentes';

  @override
  String get foldersInUse => 'Em uso';

  @override
  String get foldersUse => 'Usar';

  @override
  String get foldersHowto => 'Como funciona';

  @override
  String get foldersHowtoBody =>
      'O seletor de pastas do Android entrega uma árvore de documentos. O app guarda a URI e a permissão; nada é copiado nem enviado para fora do aparelho.';

  @override
  String get foldersPermissionNote =>
      'Se a permissão for revogada pelo sistema, escolha a pasta novamente.';

  @override
  String get foldersPermissionTitle => 'Acesso à pasta perdido';

  @override
  String get foldersPermissionBody =>
      'O Android revogou a permissão da pasta. Escolha outra vez para reanalisar a biblioteca.';

  @override
  String get foldersGrantAccess => 'Conceder acesso aos arquivos';

  @override
  String get controlsTitle => 'Controles';

  @override
  String get controlsSubtitle =>
      'Aparência e mapeamento dos controles na tela e do gamepad.';

  @override
  String get controlsPreview => 'Prévia';

  @override
  String get controlsLayout => 'Layout e toque';

  @override
  String get controlsGamepadNone => 'Nenhum gamepad conectado.';

  @override
  String controlsGamepadConnected(String name) {
    return 'Conectado: $name';
  }

  @override
  String controlsGamepadId(int id) {
    return 'ID $id';
  }

  @override
  String get controlsGamepadOpen => 'Configurar controle físico';

  @override
  String get controlsGamepadOpenSummary =>
      'Detecção, controle ativo, mapeamento e teste de entrada.';

  @override
  String get physicalGamepadTitle => 'Controle físico';

  @override
  String get physicalGamepadDevices => 'Controles detectados';

  @override
  String get physicalGamepadAuto => 'Automático (primeiro conectado)';

  @override
  String get physicalGamepadActive => 'Ativo';

  @override
  String get physicalGamepadButtons => 'Botões';

  @override
  String get physicalGamepadAxes => 'Eixos';

  @override
  String get physicalGamepadUnbound => 'Não vinculado';

  @override
  String get physicalGamepadListening => 'Aperte um botão do controle…';

  @override
  String get physicalGamepadListeningAxis => 'Mova um eixo do controle…';

  @override
  String get physicalGamepadReset => 'Restaurar padrão';

  @override
  String get physicalGamepadTest => 'Teste de entrada';

  @override
  String get physicalGamepadTestHint =>
      'Aperte um botão ou mova um eixo para ver aqui.';

  @override
  String physicalGamepadTestLast(String entry) {
    return 'Última entrada: $entry';
  }

  @override
  String get physicalGamepadTriggersNote =>
      'Os gatilhos analógicos (L2/R2) sempre vão para L/R; os botões de clique dos analógicos (L3/R3) não têm ação no jogo.';

  @override
  String get physicalButtonDpadUp => 'D-pad para cima';

  @override
  String get physicalButtonDpadDown => 'D-pad para baixo';

  @override
  String get physicalButtonDpadLeft => 'D-pad para esquerda';

  @override
  String get physicalButtonDpadRight => 'D-pad para direita';

  @override
  String get physicalButtonA => 'Botão A';

  @override
  String get physicalButtonB => 'Botão B';

  @override
  String get physicalButtonX => 'Botão X';

  @override
  String get physicalButtonY => 'Botão Y';

  @override
  String get physicalButtonShoulderL => 'Ombro esquerdo (L1)';

  @override
  String get physicalButtonShoulderR => 'Ombro direito (R1)';

  @override
  String get physicalButtonStart => 'Start';

  @override
  String get physicalButtonSelect => 'Select';

  @override
  String get physicalStickLeft => 'Analógico esquerdo';

  @override
  String get physicalStickRight => 'Analógico direito';

  @override
  String physicalStickAxis(String stick, String axis) {
    return '$stick — eixo $axis';
  }

  @override
  String get controlsNoteInput =>
      'A prévia é interativa e as preferências são reais.';

  @override
  String get controlsInputLimitation =>
      'Limitação atual: o backend Android de entrada ainda não encaminha os controles ao guest. O JNI recebe os eventos, mas o mapeamento para o jogo ainda está em desenvolvimento.';

  @override
  String get profilesTitle => 'Perfis de controles';

  @override
  String get profilesSubtitle =>
      'Um perfil por jogo, como no Winlator. Toque num perfil para editar o layout.';

  @override
  String profilesForGame(String name) {
    return 'Para o jogo: $name';
  }

  @override
  String get profilesGlobalScope =>
      'Sem jogo selecionado: a escolha vale como global.';

  @override
  String get profilesCreate => 'Criar perfil';

  @override
  String get profilesCreateTitle => 'Novo perfil';

  @override
  String get profilesNameLabel => 'Nome';

  @override
  String get profilesNameHint => 'Ex.: Madagascar — plataforma';

  @override
  String get profilesModeLabel => 'Modo';

  @override
  String get profilesFromLabel => 'A partir de';

  @override
  String get profilesFromDefault => 'Padrão (overlay como hoje)';

  @override
  String get profilesEmptyTitle => 'Só o perfil Padrão por enquanto';

  @override
  String get profilesEmptyBody =>
      'Crie um perfil para este jogo — ou duplique o Padrão e ajuste o layout sem perder o original.';

  @override
  String profilesElements(int n) {
    String _temp0 = intl.Intl.pluralLogic(
      n,
      locale: localeName,
      other: '$n elementos',
      one: '$n elemento',
    );
    return '$_temp0';
  }

  @override
  String get profilesActiveGame => 'Ativo neste jogo';

  @override
  String get profilesActiveGlobal => 'Ativo (global)';

  @override
  String get profilesDefaultBadge => 'Padrão';

  @override
  String get profilesUseForGame => 'Usar neste jogo';

  @override
  String profilesUseGlobalForMode(String mode) {
    return 'Usar como global ($mode)';
  }

  @override
  String get profilesClearGame => 'Voltar ao global neste jogo';

  @override
  String get profilesEdit => 'Editar layout';

  @override
  String get profilesDuplicate => 'Duplicar';

  @override
  String get profilesRename => 'Renomear';

  @override
  String get profilesRenameTitle => 'Renomear perfil';

  @override
  String get profilesDelete => 'Apagar';

  @override
  String get profilesDeleteTitle => 'Apagar perfil?';

  @override
  String profilesDeleteBody(String name) {
    return 'O perfil $name será apagado. Se ele era o ativo, o Padrão volta a valer.';
  }

  @override
  String get profilesImport => 'Importar';

  @override
  String get profilesExport => 'Exportar';

  @override
  String get profilesImported => 'Perfil importado.';

  @override
  String get profilesImportError =>
      'Não consegui ler esse arquivo como perfil.';

  @override
  String get profilesExported => 'Perfil exportado.';

  @override
  String get profilesExportError => 'Não consegui escrever o arquivo.';

  @override
  String get profilesModeGamepad => 'Gamepad';

  @override
  String get profilesModeKeyboard => 'Teclado';

  @override
  String get profilesModeKeyboardAsGamepad => 'Teclado→Pad';

  @override
  String get savesTitle => 'Estados salvos';

  @override
  String get savesUnavailableTitle => 'Ainda não disponível neste núcleo';

  @override
  String get savesUnavailableShort => 'Indisponível';

  @override
  String get savesUnavailableBody =>
      'O crate emu-state é um esqueleto e o Machine ainda não serializa. Não existe botão de salvar que funcione hoje.';

  @override
  String get savesWhyTitle => 'Por que não tem um botão?';

  @override
  String get savesWhyBody =>
      'Um botão que finge salvar seria pior do que a ausência. Quando o núcleo expuser snapshots, esta tela ganha a lista de estados e as ações de importar/exportar.';

  @override
  String get gamePreparing => 'Preparando o jogo';

  @override
  String get gamePreparingBody =>
      'Entregando a superfície ao núcleo nativo e aplicando a configuração.';

  @override
  String get gamePaused => 'Pausado';

  @override
  String get nameEntryOpen => 'Digitar nome no teclado';

  @override
  String get nameEntryTitle => 'Digitar no jogo';

  @override
  String get nameEntryLabel => 'Nome';

  @override
  String get nameEntryConfirmEnter => 'Confirmar com ENTER no final';

  @override
  String get nameEntrySend => 'Digitar';

  @override
  String nameEntryUnsupportedChars(String chars) {
    return 'Sem tecla correspondente — não serão digitados: $chars';
  }

  @override
  String get gameFinishedTitle => 'Jogo encerrado';

  @override
  String get gameFinishedBody =>
      'O núcleo retornou. Volte para a biblioteca quando quiser.';

  @override
  String get gameNativeMissingTitle => 'Núcleo nativo ausente';

  @override
  String get gameNativeMissingBody =>
      'Este APK não tem libemu.so. Compile pelo workflow android.yml, que empacota a biblioteca Rust.';

  @override
  String get overlayStats => 'Estatísticas';

  @override
  String overlayFpsFormat(int n) {
    return 'FPS $n';
  }

  @override
  String overlayDetailFormat(String count, String mode) {
    return 'inst $count · $mode';
  }

  @override
  String get statsModeJit => 'JIT';

  @override
  String get statsModeInterp => 'Interp';

  @override
  String get errorGenericTitle => 'Algo deu errado';

  @override
  String get errorStartTitle => 'Falha ao iniciar o jogo';

  @override
  String get errorStartBody =>
      'O núcleo não conseguiu carregar o .exe. Confira se a pasta contém o jogo e se o APK tem a biblioteca nativa.';

  @override
  String get errorFolderLostTitle => 'Pasta inacessível';

  @override
  String get errorFolderLostBody =>
      'A permissão da pasta foi perdida. Escolha a pasta novamente.';

  @override
  String get aboutTitle => 'Sobre';

  @override
  String get aboutSubtitle => 'Versão, núcleo, licenças e logs';

  @override
  String get aboutOpen => 'Abrir';

  @override
  String get aboutBuild => 'Build';

  @override
  String aboutVersion(String version) {
    return 'Versão $version';
  }

  @override
  String get aboutNative => 'Núcleo nativo';

  @override
  String get aboutNativeMissing => 'Ausente neste APK';

  @override
  String get aboutNativeSummary => 'libemu.so (Rust) via JNI';

  @override
  String get aboutAbis => 'ABIs do aparelho';

  @override
  String aboutDevice(String make, String model) {
    return '$make $model';
  }

  @override
  String get aboutAndroid => 'Android';

  @override
  String get aboutCoreCaps => 'O que o núcleo faz hoje';

  @override
  String get aboutCoreCapsBody =>
      'JIT/interpretador, resolução interna, contador de instruções e limitação do laço. O backend Android de GPU e input ainda está em desenvolvimento.';

  @override
  String get aboutLimitationsBody =>
      'Limitações: sem apresentação de vídeo Android, sem save states, áudio mudo e entrada do guest ainda não encaminhada. Nenhuma opção falsa é mostrada como funcional.';

  @override
  String get aboutLicenses => 'Licenças';

  @override
  String get aboutLicensesBody =>
      'Interface em Flutter (BSD-3). Kotlin: Apache-2.0. Rust e crates: MIT/Apache-2.0. Instrument Sans: SIL OFL 1.1. O jogo do usuário não é incluído nem distribuído.';

  @override
  String get aboutLogs => 'Logs da sessão';

  @override
  String get aboutLogsSummary => 'Exporte ou copie o diário desta sessão.';

  @override
  String get aboutLogsEmpty => 'Nenhum evento registrado ainda.';

  @override
  String get aboutExportLogs => 'Exportar';

  @override
  String get aboutCopyLogs => 'Copiar';

  @override
  String get aboutExportSuccess => 'Log exportado.';

  @override
  String get aboutExportError => 'Não foi possível exportar o log.';

  @override
  String get aboutCopySuccess => 'Log copiado.';

  @override
  String get aboutCopyError => 'Não foi possível copiar o log.';

  @override
  String get aboutSource => 'Código-fonte';

  @override
  String get aboutSourceBody =>
      'O projeto é desenvolvido em Rust (núcleo), Kotlin (ponte e domínio Android) e Flutter/Dart (interface).';

  @override
  String get aboutPrivacyTitle => 'Privacidade';

  @override
  String get aboutPrivacyBody =>
      'A pasta do jogo é lida localmente via SAF. O app não envia arquivos do jogo nem logs para servidores.';

  @override
  String get controlDpadUp => 'Direcional para cima';

  @override
  String get controlDpadDown => 'Direcional para baixo';

  @override
  String get controlDpadLeft => 'Direcional para a esquerda';

  @override
  String get controlDpadRight => 'Direcional para a direita';

  @override
  String get controlButtonA => 'Botão A';

  @override
  String get controlButtonB => 'Botão B';

  @override
  String get controlButtonX => 'Botão X';

  @override
  String get controlButtonY => 'Botão Y';

  @override
  String get controlShoulderL => 'Gatilho L';

  @override
  String get controlShoulderR => 'Gatilho R';

  @override
  String get controlStart => 'Iniciar';

  @override
  String get controlSelect => 'Selecionar';

  @override
  String controlKeyButton(String label) {
    return 'Tecla $label';
  }

  @override
  String get controlStickLeft => 'Analógico esquerdo';

  @override
  String get controlStickRight => 'Analógico direito';

  @override
  String get settingsDiagnostic => 'Diagnóstico do núcleo';

  @override
  String get settingsDiagnosticSummary =>
      'Lê de volta as configurações que o JNI aceitou.';

  @override
  String get settingsDiagnosticTitle => 'Ponte JNI';

  @override
  String get settingsDiagnosticUnavailable =>
      'libemu.so não está carregada neste APK.';

  @override
  String settingsDiagnosticResult(
    String version,
    int req,
    int eff,
    int w,
    int h,
    int fps,
    String jit,
  ) {
    return 'versão: $version\ncpu pedido: $req\ncpu efetivo: $eff\ndisplay: $w x $h\nfps: $fps\nJIT suportado: $jit';
  }

  @override
  String settingsDiagnosticError(String error) {
    return 'Falha ao ler o núcleo: $error';
  }
}
