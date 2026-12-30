import { arrow, blue, dot, gold, grey, guide, line, note, part, sketch, span, stock, tool } from './Sketch.tsx';

function cylinder(x: number) {
  return <g transform={`translate(${x} 0)`}>
    {part('M12 20H99A12 30 0 0 1 99 80H12A12 30 0 0 1 12 20Z')}
    <ellipse cx="12" cy="50" rx="12" ry="30" stroke={grey} />
  </g>;
}

export const featureSketches = {
  machineOverOpenings: () => sketch(<>
    {[false, true].map(over => <g key={String(over)} transform={`translate(${over ? 151 : 9} 0)`}>
      <path d="M4 20H122V85H4Z M47 53A14 14 0 1 0 19 53A14 14 0 1 0 47 53Z M69 37H101V69H69Z"
        fill="var(--press)" fill-rule="evenodd" stroke={grey} stroke-width="1.4" />
      {line('M12 31H114 M12 75H114', blue, 1.7)}
      {line(over ? 'M12 53H114' : 'M12 53H17 M49 53H67 M103 53H114', blue, 1.7)}
      {note(63,105,over ? 'On' : 'Off')}
    </g>)}
  </>),
  surfaceSelection: () => sketch(<>
    {[false, true].map(outline => <g key={String(outline)} transform={`translate(${outline ? 150 : 6} 0)`}>
      {part('M4 37L31 17H126L99 37V80H4ZM99 37L126 17V60L99 80')}
      <path d="M17 35L35 21H108L90 35Z" fill={outline ? 'none' : 'var(--accent-bg)'}
        stroke={blue} stroke-width={outline ? 2.4 : 1.4} />
      {outline ? <>{dot(17,35)}{dot(35,21)}{dot(108,21)}{dot(90,35)}
        {guide('M17 38V64M90 38V64')}{span(17,61,90,61)}</>
        : <>{line('M27 31H91L96 27H32L37 23H101', blue, 1.7)}{dot(63,27)}</>}
      {note(64,103,outline ? 'Projected limit' : 'Surface contact')}
    </g>)}
  </>),
  floorSelection: () => sketch(<>
    {[false, true].map(indexed => <g key={String(indexed)} transform={`translate(${indexed ? 151 : 9} 0)`}>
      {part('M4 80V55H21L94 27H121V80Z')}
      {line('M21 55L94 27', indexed ? blue : gold, 3)}
      <g transform={`translate(57 41) rotate(${indexed ? -21 : 0})`}>
        {stock('M-10 -38H10V-4H-10Z')}{arrow(19,-34,19,-5)}
      </g>
      {note(61,103,indexed ? 'Square to tool' : 'Sloped face')}
    </g>)}
  </>),
  loopLimit: () => sketch(<>
    {[false, true].map(center => <g key={String(center)} transform={`translate(${center ? 151 : 8} 0)`}>
      <rect x="10" y="19" width="106" height="65" rx="19" stroke={grey} stroke-width="2" />
      {center ? line('M10 65V38Q10 19 29 19H97Q116 19 116 38V66')
        : line('M22 65V38Q22 31 29 31H97Q104 31 104 38V66')}
      {tool(66, center ? 19 : 31,12)}
      {note(63,105,center ? 'Center on loop' : 'Tool inside')}
    </g>)}
  </>),
  profileSelection: () => sketch(<>
    {[true, false].map(wall => <g key={String(wall)} transform={`translate(${wall ? 4 : 149} 0)`}>
      {part('M10 40L39 14H126L97 40V81H10ZM97 40L126 14V55L97 81')}
      {wall ? <><path d="M10 40H97V81H10Z" fill="var(--accent-bg)" stroke={blue} stroke-width="1.8" />
        {dot(53,60)}{arrow(11,85,97,85)}</>
        : <>{line('M10 40L39 14H126L97 40Z',blue,2.4)}{dot(97,40)}{dot(10,40)}</>}
      {note(66,105,wall ? 'Wall face' : 'Face contour')}
    </g>)}
  </>),
  rotarySelection: () => sketch(<>
    {[true, false].map(band => <g key={String(band)} transform={`translate(${band ? 10 : 154} 0)`}>
      {cylinder(0)}
      <path d="M24 20H79A12 30 0 0 1 79 80H24A12 30 0 0 0 24 20Z" fill={band ? 'var(--amber-bg)' : 'none'} stroke={grey} />
      <path d="M36 36H90Q94 48 90 64H36Q40 48 36 36Z" fill="var(--accent-bg)" stroke={blue} />
      {band ? [34,45,56,67].map(x => <path key={x} d={`M${x} 20a12 30 0 0 1 0 60`} stroke={gold} stroke-width="2" />)
        : line('M41 41H86V47H42V53H86V59H41',blue,1.5)}
      {note(56,104,band ? 'Band limits' : 'Surface contact')}
    </g>)}
  </>),
  wrappedSelection: () => sketch(<>
    {[0,1].map(i => <g key={i} transform={`translate(${12+i*144} 0)`}>
      {cylinder(0)}
      <path d="M34 26H83Q101 44 83 70H34Q52 44 34 26Z"
        fill={i ? 'none' : 'var(--accent-bg)'} stroke={blue} stroke-width={i ? 2.5 : 1.2} />
      {i ? <>{dot(34,26)}{dot(83,26)}{dot(83,70)}{dot(34,70)}</> : dot(66,48)}
      {note(56,103,i ? 'Closed contour' : 'Faces')}
    </g>)}
  </>),
  boreReserve: () => sketch(<>
    {part('M20 39H116V86H170V39H266V105H20Z')}{stock('M116 39H170V86H116Z')}
    {guide('M20 17H266V39H20Z')}{arrow(48,28,237,28)}
    {line('M143 65H183',gold,1.3)}{note(220,70,'Reserved',gold)}
  </>),
  boreLength: () => sketch(<>
    {part('M18 18H58V50H83V100H18ZM182 18H142V50H117V100H182Z')}
    {guide('M58 18H142M58 50H202M117 100H202')}
    {span(100,18,100,50)}{note(217,22,'Recess')}
    {line('M143 18H184',grey,1)}{span(198,50,198,100)}{note(242,80,'Length',blue)}
  </>),
  boreExit: () => sketch(<>
    {part('M20 24H61V78H20ZM149 24H190V78H149Z')}
    {guide('M20 78H212M105 99H212')}
    {line('M106 10V99H149V10')}{line('M106 50L149 18M106 78L149 46M117 98L149 74',blue,1.3)}
    {line('M62 19C62 35 147 35 147 19M62 39C62 55 147 55 147 39M62 59C62 75 147 75 147 59',gold,1.4)}
    {span(203,78,203,99)}{note(241,93,'Extra',blue)}
  </>),
  drillPoint: () => sketch(<>
    {part('M21 26H64V76L95 94L126 76V26H149V108H21Z')}
    {line('M64 11V76L95 94L126 76V11M64 76H126')}
    {span(64,24,126,24)}{guide('M127 76H188M95 94H188')}
    {note(209,67,'Full diameter')}{note(215,99,'Tip',blue)}
  </>),
  turnDrop: () => sketch(<>
    {guide('M40 11V88M160 11V88')}
    {[0,1,2].map(n => <g transform={`translate(0 ${n*28})`} key={n}>
      {line('M40 14C40 35 160 49 160 28')}
      {line('M160 28C160 7 40 21 40 42',grey,1.4,'4 4')}
    </g>)}
    {guide('M161 28H195M161 56H195')}{span(188,28,188,56)}{note(232,46,'1 turn')}
  </>),
  peckMoves: () => sketch(<>
    {[0,140].map((x,i) => <g key={x} transform={`translate(${x+20} 0)`}>
      {guide('M4 14H104')}{part('M4 28H104V87H4Z')}
      {line(i ? 'M18 45L54 34V63L90 52' : 'M18 45L54 14V63L90 14',gold,1.6)}
      {arrow(18,14,18,45)}{arrow(54,i ? 34 : 14,54,63)}{arrow(90,i ? 52 : 14,90,81)}
      {note(54,105,i ? 'G73 · short lift' : 'G83 · full lift')}
    </g>)}
  </>),
  bottomPause: () => sketch(<>
    {part('M26 29H46V93H161V29H181V108H26Z')}
    {arrow(77,14,77,79)}{arrow(132,79,132,14)}
    <circle cx="104" cy="77" r="12" stroke={gold} stroke-width="2" />
    {line('M104 69V77L110 80',gold,2)}
    {note(231,80,'Dwell',gold)}
  </>),
  finishRing: () => sketch(<>
    <circle cx="75" cy="59" r="47" stroke={grey} stroke-width="1.5" />
    <circle cx="75" cy="59" r="40" stroke={gold} stroke-opacity=".5" stroke-width="13" />
    <circle cx="75" cy="59" r="33" stroke={blue} stroke-width="2" />
    {dot(75,59,grey)}{span(108,59,122,59)}{line('M127 59H173',grey,1)}
    {note(219,54,'Last cut')}{note(219,71,'per side',gold)}
  </>),
  externalThread: () => sketch(<>
    {part('M66 10H186L171 22L186 34L171 46L186 58L171 70L186 82L171 94L186 106H66L81 94L66 82L81 70L66 58L81 46L66 34L81 22Z')}
    {span(81,70,171,70)}{note(126,51,'Root Ø',blue)}
    {guide('M190 10H243M190 34H243')}{span(238,10,238,34)}{note(243,54,'Pitch',blue)}
  </>),
  threadSection: () => sketch(<>
    {part('M23 10H80L65 22L80 34L65 46L80 58L65 70L80 82L65 94L80 106H23Z')}
    {part('M171 10H221V106H171L186 94L171 82L186 70L171 58L186 46L171 34L186 22Z')}
    {span(65,70,186,70)}{note(125,51,'Major Ø',blue)}
    {guide('M190 22H243M190 46H243')}{span(238,22,238,46)}{note(251,65,'Pitch',blue)}
  </>),
  threadTravel: () => sketch(<>
    {[0,140].map((x,i) => <g key={x} transform={`translate(${x+21} 0)`}>
      {part('M0 10H16V80H93V10H109V91H0Z')}
      {[0,15,30,45].map(y => <g key={y} transform={`translate(0 ${y})`}>
        {line('M19 16L90 28',grey,1.6)}
      </g>)}
      {i ? arrow(54,12,54,72) : arrow(54,72,54,12)}
      {note(54,109,i ? 'Top-down' : 'Bottom-up')}
    </g>)}
  </>),
  bevelWidth: () => sketch(<>
    {part('M27 40H125L180 95V107H27Z')}{guide('M125 40H180V95')}
    {line('M125 40L180 95',gold,3)}{guide('M125 16V38M180 16V38')}{span(125,20,180,20)}
    {note(216,25,'Width',blue)}{note(84,73,'Chamfer')}
  </>),
  traceDatum: () => sketch(<>
    {guide('M20 24H266')}{note(143,18,'Stock top',grey)}
    {part('M20 46H87L143 77H266V106H20Z')}
    {line('M20 69H87L143 100H266')}{span(59,46,59,69)}{span(229,77,229,100)}
    {note(199,60,'Edge')}{note(67,94,'Trace',blue)}
  </>),
  cylinderPaths: () => sketch(<>
    {cylinder(14)}{cylinder(158)}
    {[40,60,80,100].map(x => <g key={x}>{line(`M${x} 20a12 30 0 0 1 0 60`)}</g>)}
    {line('M178 27H264M182 42H268M182 58H268M178 73H264')}
    {note(70,104,'Around')}{note(213,104,'Along')}
  </>),
  radialDrop: () => sketch(<>
    <circle cx="75" cy="59" r="48" stroke={grey} stroke-width="1.5" />
    <circle cx="75" cy="59" r="29" stroke={blue} stroke-width="2" />
    {dot(75,59,grey)}{guide('M75 59H147')}{span(104,59,123,59)}
    {note(207,64,'Into the stock')}
  </>),
  axisBand: () => sketch(<>
    {part('M35 29H251Q273 60 251 91H35Q13 60 35 29Z')}
    {stock('M82 29H198V91H82Z')}{guide('M14 60H272')}
    {arrow(69,17,102,17)}{arrow(185,17,218,17)}
    {note(140,50,'Band',gold)}{note(82,108,'Start')}{note(198,108,'End')}
  </>),
  ballShift: () => sketch(<>
    {part('M23 106A71 71 0 0 1 165 106Z')}{dot(94,106,grey)}
    {line('M112 7V23A23 23 0 0 0 158 23V7')}
    {guide('M94 8V102M135 8V55')}{span(94,18,135,18)}
    {dot(125,44,gold)}{line('M130 44H190',gold,1.4)}{note(226,49,'Contact',gold)}
  </>),
};
