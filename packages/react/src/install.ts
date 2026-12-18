// Imported first by a bundle for Hermes: installs the timers React's
// scheduler captures when it loads (imports are evaluated before the
// importing module's code, so calling installTimers() after them is too
// late).

import { installTimers } from "./timers";

installTimers();
