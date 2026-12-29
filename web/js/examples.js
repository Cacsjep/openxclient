// What the assistant can be asked, shown without the model when somebody asks for help (4.5.8): the words that ask for
// it, and the questions, some with names of this system out of what the page shows this user. No page in it, so
// `node tools\examples-check.mjs` runs it.

const ASKS = new Set(['help', 'help me', 'examples', 'show examples', 'show me examples', 'show me some examples', 'give me examples', 'give me some examples',
  'what can you do', 'what can you do for me', 'what can you do here', 'what else can you do', 'what do you do', 'what are you able to do', 'how can you help', 'how can you help me', 'what can you help with', 'what can you help me with',
  'what can i ask', 'what can i ask you', 'what can i do here', 'what can i say', 'what should i ask', 'what questions can i ask']);

/** Whether the whole of the words asks what can be asked: "help me rename a camera" is a question for the model. */
export const asksForExamples = (text) => ASKS.has(text.toLowerCase().replace(/[^a-z]+/g, ' ').trim().replace(/^(hi|hey|hello|please) /, '').replace(/ please$/, ''));

// A name goes into a question as if the user had typed it: one that is long or no single line is not offered.
const fits = (name) => typeof name === 'string' && name.trim() === name && /^[^\p{C}\u2028\u2029]{1,60}$/u.test(name);

/** The questions. `cameras`, `groups` and `roles` are names, the best first; a kind without a name has no question. */
export function examples({ cameras = [], groups = [], roles = [], admin = false, changes = false }) {
  const cams = cameras.filter(fits);
  const [group] = groups.filter(fits);
  const [role] = roles.filter(fits);
  const [first, second = first] = cams;
  return [
    first && `Show ${first}`,
    group && `Show the group ${group}`,
    'Which cameras are offline?',
    'Is everything OK?',
    // In place of the storages for an administrator: at most ten are shown.
    admin ? 'Did a rule of XRules fail today?' : 'How full are the storages?',
    'Any new alarms?',
    second && `Model and firmware of ${second}?`,
    admin && 'How many device licences do we have left?',
    admin && role && `Who is in the role ${role}?`,
    changes && second && `Set ${second} to 10 frames a second`,
  ].filter(Boolean);
}
