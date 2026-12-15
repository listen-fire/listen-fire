// The judge's prompts live as files beside this module so a prompt edit is a
// prompt diff, not a code diff. They are taken in as text when the component is
// built (and when a test loads them), so the module reads no disk.

import entityMatchSystem from './prompts/entity_match.system.md';
import entityMatchUser from './prompts/entity_match.user.md';
import jevEvidence from './prompts/jev_evidence.md';
import jevSame from './prompts/jev_same.md';

export type PromptName = 'entity_match.system' | 'entity_match.user' | 'jev_same' | 'jev_evidence';

// The editor's final newline is not part of the prompt.
const PROMPTS: Readonly<Record<PromptName, string>> = {
  'entity_match.system': entityMatchSystem.replace(/\n$/, ''),
  'entity_match.user': entityMatchUser.replace(/\n$/, ''),
  jev_same: jevSame.replace(/\n$/, ''),
  jev_evidence: jevEvidence.replace(/\n$/, ''),
};

export function promptText(name: PromptName): string {
  return PROMPTS[name];
}

/** Fill `{{{key}}}` slots in one pass, so a filled-in value that itself looks
 *  like a slot is never filled again. An unknown key fills as nothing. */
export function fillSlots(template: string, values: Record<string, string>): string {
  return template.replace(/{{{([^}]+)}}}/g, (_, key: string) => (key in values ? values[key] : ''));
}
