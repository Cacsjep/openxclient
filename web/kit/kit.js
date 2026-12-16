// One import that registers every tag of the kit.
import { Switch, Check, Seg, Radio, Tabs } from './elements/choice.js';
import { Field, NumberField, Slider } from './elements/field.js';
import { Select, Menu } from './elements/select.js';
import { Color, DateField } from './elements/pick.js';
import { Meter, Table, Tiles, Split } from './elements/show.js';
import { Dialog } from './elements/overlay.js';
import { Icon, Spinner, Progress, Empty, Banner, Theme } from './elements/status.js';
import { EventPicker } from './components/event-picker.js';
import { Live } from './components/live.js';
import { Draw } from './components/draw.js';
import { Params } from './components/params.js';
import { Log } from './components/log.js';
import { Files } from './components/files.js';
import { Status, EventLog } from './components/status.js';
import { Ptz } from './components/ptz.js';

export { get, getAllowed, lower, getText, send, watch, setFake } from './core/http.js';
export { icon, iconNames } from './core/icons.js';
export { openPopup } from './core/popup.js';
export { toast, confirmDialog } from './elements/overlay.js';

/** Every element and component, for the docs and the gallery. Elements first, then the camera components. */
export const all = [Switch, Check, Seg, Radio, Tabs, Field, NumberField, Slider, Select, Menu, Color, DateField, Dialog, Icon, Spinner, Progress, Meter, Tiles, Table, Split, Empty, Banner, Theme, Status, EventLog, Live, Ptz, Draw, Params, Log, Files, EventPicker];
