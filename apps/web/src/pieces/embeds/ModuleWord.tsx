import { moduleName } from '../../modules/names'

/**
 * A module's name in a sentence, such as "Sheets". Its own small chunk, for a
 * line that is rarely shown in a view many pages load: the view then doesn't
 * wait for the names.
 */
export default function ModuleWord({ module }: { module: string }) {
  return <>{moduleName(module)}</>
}
