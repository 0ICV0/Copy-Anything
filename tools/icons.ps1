Add-Type -AssemblyName PresentationCore
$src=Get-Content upstream/Edge-Drop-main/src/components/phosphorPaths.ts -Raw
$src.Substring(0,$src.IndexOf('*/')+2)|Set-Content Phosphor-LICENSE.txt -Encoding utf8
$buf=[System.IO.MemoryStream]::new()
$bw=[System.IO.BinaryWriter]::new($buf)
foreach($n in 'caretRight','caretLeft','x','magnifyingGlass','gearSix','textT','link','image','files','palette','smiley','check','caretUp','caretDown','clipboardText','folderOpen','stack','copy','pushPin','arrowsOutSimple','dotsSixVertical','downloadSimple','arrowsClockwise','clipboard','trash','heart','info','sparkle'){
 if($src -notmatch "  $($n): '([^']+)'"){throw $n}
 $g=[Windows.Media.Geometry]::Parse($Matches[1]).GetFlattenedPathGeometry(0.35,[Windows.Media.ToleranceType]::Absolute)
 $bw.Write([byte]$n.Length);$bw.Write([Text.Encoding]::ASCII.GetBytes($n));$bw.Write([byte]$g.Figures.Count)
 foreach($fig in $g.Figures){
 $pts=@($fig.StartPoint)
 foreach($s in $fig.Segments){if($s.Points){$pts+=$s.Points}else{$pts+=$s.Point}}
 $bw.Write([uint16]$pts.Count)
 foreach($pt in $pts){$bw.Write([int16]($pt.X*32));$bw.Write([int16]($pt.Y*32))}
 }
}
[IO.File]::WriteAllBytes("$PWD/assets/icons.bin",$buf.ToArray())

