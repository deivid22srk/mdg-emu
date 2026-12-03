package com.mdgemu

import android.app.Application

/**
 * Application do MDG Emu.
 *
 * Por enquanto não tem estado próprio; existe para centralizar pontos que
 * precisarão rodar uma vez (ex.: instalar um handler de crash, pré-aquecer o
 * backend Vulkan). O carregamento da biblioteca nativa fica em
 * [MainActivity] para que a ausência de `libemu.so` vire uma mensagem clara,
 * não um crash na inicialização.
 */
class MdgApplication : Application()
