// The invented repositories of fixtures/board.json, as the board counts them.
export type Count = [now: number | null, added?: number, closed?: number];
export interface Repo {
  name: string;
  state: 'bad' | 'warn' | 'ok' | 'all';
  status: string[];
  prs: Count;
  checks?: Array<['bad' | 'warn' | 'ok' | 'wait', number]>;
  issues: Count;
  bugs: Count;
  commits: number;
  merged: number;
  unreleased: Count;
  since?: string;
  due?: boolean;
  last?: string;
}
export const repos: Repo[] = [
  { name: 'All', state: 'all', status: ['2 failing', '4 to check'], prs: [10, 2, 8], checks: [['bad', 3], ['warn', 1], ['wait', 1], ['ok', 5]], issues: [72, 15], bugs: [26, 10], commits: 6, merged: 8, unreleased: [103, 6] },
  { name: 'almacen', state: 'bad', status: ['2 PRs failing', '1 high alert', '2 warnings'], prs: [3, 1, 1], checks: [['bad', 2], ['wait', 1]], issues: [20, 14], bugs: [10, 9], commits: 1, merged: 1, unreleased: [12, 1], since: 'v1.8.0', last: '1 h' },
  { name: 'brujula', state: 'bad', status: ['1 PR failing', '2 PRs overlap'], prs: [3, 1, 4], checks: [['bad', 1], ['warn', 1], ['ok', 1]], issues: [8], bugs: [3], commits: 1, merged: 4, unreleased: [20, 1], since: 'v2.5.0', last: '1 h' },
  { name: 'cometa', state: 'warn', status: ['46 unreleased'], prs: [0, 0, 3], issues: [11], bugs: [6], commits: 1, merged: 3, unreleased: [46, 1], since: 'v2.7.0', due: true, last: '1 h' },
  { name: 'espiga', state: 'warn', status: ['2 issues over 30 days'], prs: [2], checks: [['ok', 2]], issues: [8], bugs: [1], commits: 1, merged: 0, unreleased: [9, 1], since: 'v0.14.0', last: '1 h' },
  { name: 'faro', state: 'warn', status: ['8 unreleased'], prs: [1], checks: [['ok', 1]], issues: [7], bugs: [0], commits: 0, merged: 0, unreleased: [8], since: 'v1.5.0', due: true, last: '40 h' },
  { name: 'islote', state: 'warn', status: ['1 high alert'], prs: [1], checks: [['ok', 1]], issues: [5], bugs: [2], commits: 1, merged: 0, unreleased: [3, 1], since: 'v2.4.0', last: '2 h' },
  { name: 'girasol', state: 'ok', status: ['No warnings'], prs: [0], issues: [4, 1], bugs: [4, 1], commits: 0, merged: 0, unreleased: [null], last: '2 h' },
  { name: 'huerto', state: 'ok', status: ['No warnings'], prs: [0], issues: [9], bugs: [0], commits: 1, merged: 0, unreleased: [5, 1], since: 'v0.27.0', last: '3 h' },
  { name: 'jardin', state: 'ok', status: ['No warnings'], prs: [0], issues: [0], bugs: [0], commits: 0, merged: 0, unreleased: [0], since: 'v1.0.0', last: '10 h' },
];
export const periods = ['Since today 13:46', 'Today', '24 h', 'This week', 'Last week', 'This month'];
