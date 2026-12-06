#pragma once

namespace CutsceneSkip {

void Init(bool enabled, bool hostSync = true, bool clientCanSkipInCoop = false);
void Shutdown();

} // namespace CutsceneSkip
