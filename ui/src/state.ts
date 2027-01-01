import type { Capabilities, Workspace } from './api'

export type View = 'start' | 'morning' | 'sleep' | 'menu' | 'retest' | 'history'
export const state = {
  view: 'start' as View,
  workspace: 'real' as Workspace,
  caseId: null as number | null,
  caps: null as unknown as Capabilities,
  extension: '.txt',
  handler: '',
}
type Go = (view: View, change?: Partial<typeof state>) => Promise<void>
// Set once by main.ts; screens import this to avoid a circular dependency.
export const app = {
  go: (async () => {}) as Go,
  refresh: async () => {},
  say: (_message: string, _bad?: boolean, _keep?: boolean) => {},
}
/** Runs an action and shows any refusal from the back end. */
export async function attempt<T>(work: () => Promise<T>): Promise<T | undefined> {
  try {
    return await work()
  } catch (e) {
    app.say(typeof e === 'string' ? e : 'Something went wrong. Nothing was changed.', true)
    return undefined
  }
}
