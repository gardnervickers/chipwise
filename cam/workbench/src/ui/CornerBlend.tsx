import { redraw, S, toast } from '../app/state.ts';
import { NumberBox, Seg } from './kit.tsx';

type Blend = number | 'unbounded' | null;

// The profile can itself specify a tolerance. Neither a blank value nor
// re-entering the profile's current number means "no limit".
export function CornerBlend({profile, value, commit}: {
  profile: string, value?: Blend, commit: (value: Blend) => void,
}) {
  const limit = S.manifest!.library('machines').find((m: any) => m.id === profile)?.cornerBlendMm;
  const inherited = typeof limit === 'number' ? `${limit} mm` : 'no limit';
  return <>
    <Seg label="Corner blending" full value={value == null ? 'profile' : typeof value === 'number' ? null : value}
      choices={[{value:'profile', label:`Profile (${inherited})`}, {value:'unbounded', label:'No limit'}]}
      onPick={(v) => commit(v === 'profile' ? null : 'unbounded')} />
    <NumberBox value={typeof value === 'number' ? String(value) : ''} unit="mm"
      label="Corner blending tolerance" placeholder="Tolerance" onCommit={(text) => {
        if (text.trim() === '') { commit(null); return; }
        const mm = Number(text.replace(',', '.'));
        if (Number.isFinite(mm) && mm > 0) commit(mm);
        else { toast('Enter a positive corner tolerance in mm.'); redraw(); }
      }} />
  </>;
}
