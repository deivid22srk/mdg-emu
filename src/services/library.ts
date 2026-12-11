/**
 * Serviços da UI: fluxos que combinam comandos da ponte com estado local.
 * A seleção de pasta usa SAF no nativo (launched pela MainActivity via
 * módulo); o resultado entra no AppViewModel e volta como snapshot.
 */
import {MdgBridge} from '../native/MdgBridge';

/**
 * Abre o seletor de pasta SAF (com a pasta atual como inicial) e devolve a
 * URI escolhida (null = cancelado). O snapshot atualiza a biblioteca sozinho.
 */
export async function pickLibraryFolder(currentUri: string | null): Promise<string | null> {
  return MdgBridge.pickFolder(currentUri);
}
