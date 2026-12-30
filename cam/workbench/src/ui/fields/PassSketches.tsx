import { arrow, blue, dot, faint, gold, grey, guide, ink, line, note, part, sketch, span, stock, tool } from './Sketch.tsx';

// Show a few successive straight passes, separated into rows or offsets.
function rows(x: number, alternating: boolean) {
  return <g transform={`translate(${x} 0)`}>
    {guide(alternating ? 'M105 0V20M3 20V40' : 'M105 0L3 20M105 20L3 40')}
    {arrow(3,0,105,0)}{alternating ? arrow(105,20,3,20) : arrow(3,20,105,20)}{arrow(3,40,105,40)}
    {note(54,62,alternating ? 'Alternating' : 'One-way')}
  </g>;
}

function rowPair() {
  return <g transform="translate(0 16)">{rows(19,false)}{rows(159,true)}</g>;
}

function surfaceMarks(ball: boolean) {
  return sketch(<>
    {guide('M15 67H270')}
    {part('M20 54Q50 84 80 54Q110 84 140 54Q170 84 200 54Q230 84 260 54V87H20Z')}
    {ball ? <>{line('M73 16V30A37 37 0 0 0 147 30V16M133 16V30A37 37 0 0 0 207 30V16',grey,1.4)}
      {guide('M110 20V67M170 20V67')}</> : line('M80 48Q110 78 140 48Q170 78 200 48',gold,1.5)}
    {span(110,20,170,20)}
    {note(143,106,ball ? 'Pass spacing' : 'Feed per tooth')}
  </>);
}

function skin(wall: boolean) {
  return sketch(<>
    {part('M15 16H84V88H271V104H15Z')}
    {wall ? stock('M84 16H110V88H84Z') : stock('M84 62H271V88H84Z')}
    {wall ? <>{span(84,42,110,42)}{note(48,46,'Wall')}{note(179,47,'Per side',gold)}</>
      : <>{span(138,62,138,88)}{note(209,79,'Layer',gold)}{note(175,42,'Target below')}</>}
  </>);
}

function cornerClearance(radial: boolean) {
  return sketch(<>
    {part('M14 10H42V77H132V89H14ZM155 10H183V77H273V89H155Z')}
    {stock('M42 54H66V77H42Z')}
    {line('M42 12V54M66 77H130',blue,3)}
    {line('M183 12V77H271',blue,3)}
    {guide('M42 54H105M66 77V27')}
    {radial ? span(42,34,66,34) : span(94,54,94,77)}
    {note(72,108,'Both positive',gold)}
    {note(214,108,radial ? 'Wall leave = 0' : 'Floor gap = 0')}
  </>);
}

export const passSketches = {
  wallFoot: () => cornerClearance(true), floorFoot: () => cornerClearance(false),
  toolReach: () => sketch(<>
    {part('M37 10H134V27L119 42H52L37 27Z')}
    {line('M70 42V104H101V42M71 104L101 72M71 91L88 72M85 104L101 87')}
    {guide('M120 42H167M105 104H167')}{span(155,42,155,104)}
    {note(205,77,'Stickout')}{note(197,28,'Holder nose',grey)}
  </>),
  levelDrop: () => sketch(<>
    {stock('M17 22H83V44H143V66H204V88H268V103H17Z')}
    {guide('M87 22H263M147 44H263M208 66H263')}
    {span(233,22,233,44)}{span(233,44,233,66)}{note(148,17,'Stepdown')}
    {line('M82 34V44H142V66H203V88H266')}
  </>),
  fineStepUp: () => sketch(<>
    {part('M18 93H55L217 25H265V109H18Z')}
    {stock('M55 25H217L55 93Z')}
    {line('M55 93V72H105V50H157V28H210',blue,2)}
    {arrow(34,84,34,42)}
    {guide('M109 72H237M160 50H237')}
    {span(225,50,225,72)}
    {note(219,94,'Fine spacing')}
  </>),
  rowSpacing: () => sketch(<>
    {tool(67,55,39,grey)}{tool(122,55,39)}
    {guide('M67 55V106M122 55V106')}{span(67,102,122,102)}
    {note(219,60,'Stepover')}{line('M127 102H185L203 74',grey,1.3)}
  </>),
  radialBite: () => sketch(<>
    {stock('M14 75H272V107H14Z')}{tool(80,52,39)}
    {guide('M85 91H156')}{span(146,75,146,91)}{note(210,94,'Fresh stock',gold)}
    {arrow(137,48,236,48)}{note(186,34,'Tool travel')}
  </>),
  levelOrder: () => sketch(<>
    {[0,140].map((x,i) => <g key={x} transform={`translate(${x} 0)`}>
      {part('M10 16H22L51 80H95L124 16H136V88H10Z')}
      {[0,1,2].map(n => <g key={n} transform={`translate(0 ${n*20})`}>
        {line(`M${31+n*9} 31H${115-n*9}`,faint,1.5)}
        {note(71,27,String(i ? 3-n : n+1), blue)}
      </g>)}
      {i ? arrow(82,66,104,20) : arrow(43,20,60,65)}
      {note(72,108,i ? 'Depth first' : 'Level first')}
    </g>)}
  </>),
  wallSkin: () => skin(true), floorSkin: () => skin(false),
  feedMarks: () => surfaceMarks(false), cuspMarks: () => surfaceMarks(true),
  faceDepth: () => sketch(<>
    {part('M24 80H262V103H24Z')}{stock('M24 24H262V80H24Z')}
    {guide('M24 43H262M24 62H262')}{span(65,24,65,80)}
    {note(192,18,'Stock top',gold)}{note(159,56,'Total depth')}{note(166,96,'Last cut')}
  </>),
  finalLayer: () => sketch(<>
    {guide('M19 19H267M19 40H267')}{stock('M19 61H267V80H19Z')}{part('M19 80H267V105H19Z')}
    {arrow(28,61,72,61)}{span(236,61,236,80)}
    {note(137,35,'Earlier layers',grey)}{note(134,75,'Skim',gold)}
  </>),
  rowPaths: () => sketch(rowPair(),92),
  floorOpenings: () => sketch(<>
    {['Finish to edges', 'Keep openings', 'Bridge by width', 'Bridge and cut inside'].map((name,i) => <g key={name}
      transform={`translate(${17 + (i%2)*142} ${7 + Math.floor(i/2)*94})`}>
      {part('M0 28H27V54H83V28H110V65H0Z')}
      {i < 2 ? <>
        {guide('M27 2V29M83 2V29')}
        <g transform={`translate(${i === 0 ? 39 : 27} 0)`}>
          {line('M-17 5V27H17V5',grey,1.5)}
          {line('M0 2V27',blue,1.4,'3 3')}
          {dot(0,26)}
        </g>
        {arrow(3,24,i === 0 ? 36 : 24,24)}
        {arrow(i === 0 ? 71 : 83,24,107,24)}
      </> : <>
        {arrow(3,24,107,24)}
        {span(27,38,83,38)}
        {i === 3 && arrow(40,50,70,50,gold)}
      </>}
      {note(55,82,name)}
    </g>)}
  </>,191),
  floorPaths: () => sketch(<>
    {rowPair()}
    {[0,140].map((x,i) => <g key={x} transform={`translate(${x+18} 95)`}>
      {line('M0 0H110V46H0ZM10 10H100V36H10ZM21 20H89V26H21Z',faint,1.5)}
      {i ? arrow(0,0,36,23) : arrow(36,23,0,0)}{note(55,65,i ? 'Outside in' : 'Inside out')}
    </g>)}
  </>,171),
  rowAngle: () => sketch(<>
    {line('M42 15V94H220',grey,1.4)}{note(29,22,'Y')}{note(231,98,'X')}
    {line('M42 94L172 19M91 94L221 19M140 94L251 30')}
    {line('M77 94A35 35 0 0 0 72.31 76.5',gold)}
    {note(101,84,'30°',gold)}
  </>),
  cutSense: () => sketch(<>
    {[0,140].map((x,i) => <g key={x} transform={`translate(${x+74} 0)`}>
      {tool(0,45,23,grey)}{stock('M-56 62H56V79H-56Z')}
      {line('M-14 46A14 14 0 1 1 12 52M7 47L12 52L17 47',ink,1.6)}
      {i ? arrow(41,12,-41,12) : arrow(-41,12,41,12)}
      {note(0,101,i ? 'Conventional' : 'Climb')}
    </g>)}
  </>),
  islandOrder: () => sketch(<>
    {[0,140].map((x,i) => <g key={x} transform={`translate(${x+19} 0)`}>
      {part('M0 10H42V81H0ZM66 10H108V81H66Z')}
      {line('M7 21H35M73 21H101M7 46H35M73 46H101M7 70H35M73 70H101')}
      {guide(i ? 'M35 21H73M101 21V46M73 46H35M7 46V70M35 70H73' : 'M35 21V46M7 46V70M35 70H73M101 70V46M73 46V21')}
      {dot(7,21,gold)}{i ? arrow(43,21,63,21,gold) : arrow(35,25,35,42,gold)}
      {note(54,103,i ? 'Pattern order' : 'Nearest first')}
    </g>)}
  </>),
  edgeLap: () => sketch(<>
    <rect x="18" y="13" width="132" height="92" rx="32" stroke={grey} />
    {line('M50 26H119M34 44H135M34 62H135M42 80H126',grey)}
    <rect x="29" y="24" width="110" height="70" rx="23" stroke={blue} stroke-width="2.5" />
    {note(220,54,'Cleanup')}{line('M201 62L139 72',blue,1.4)}{dot(139,72)}
  </>),
  slopeRange: () => sketch(<>
    {part('M19 79H105L172 12H202V79H267V100H19Z')}
    {guide('M105 79H189')}{line('M143 79A38 38 0 0 0 132 52')}
    {note(56,68,'0°')}{note(160,63,'45°',blue)}{note(227,41,'90°')}
  </>),
  pencilLines: () => sketch(<>
    {part('M21 13H49V60H264V91H21Z')}
    {line('M57 13V41Q57 52 68 52H264M77 13V23Q77 32 86 32H264',grey,1.5)}
    {line('M67 13V33Q67 42 76 42H264')}{note(169,23,'Pencil line',blue)}
    {note(157,80,'One offset per side')}
  </>),
  cornerRest: () => sketch(<>
    {part('M13 12H34V85H254V106H13Z')}
    {stock('M34 46A39 39 0 0 0 73 85H34Z')}
    {tool(73,46,39,grey)}{tool(48,71,14)}
    {note(201,32,'Reference tool')}{line('M111 36H148',grey,1)}
    {note(191,70,'Rest cut',blue)}{line('M62 71H153',blue,1)}
  </>),
  blendSpan: () => sketch(<>
    {part('M14 74H272V98H14Z')}{stock('M111 74V43H272V74Z')}
    {guide('M111 43V19M50 74V19')}{span(50,22,111,22)}
    {note(163,26,'Overlap')}{note(192,61,'Rest stock',gold)}{arrow(263,74,50,74)}
  </>),
  sidePass: () => sketch(<>
    {part('M25 15H84L114 102H25Z')}
    {line('M88 19L102 60L132 50L118 9Z')}{line('M98 49L112 90L142 80L128 39Z',grey)}
    {span(150,41,160,71)}{note(213,58,'Axial step')}
  </>),
};
