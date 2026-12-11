package com.nuvio.app.features.taste

import com.nuvio.app.features.addons.AddonRepository
import com.nuvio.app.features.addons.enabledAddons
import com.nuvio.app.features.home.HomeRepository

/** Reloads Home so the For You and genre rows reflect the latest picks. */
internal fun refreshHomeForTaste() {
    HomeRepository.refresh(AddonRepository.uiState.value.addons.enabledAddons(), force = true)
}
