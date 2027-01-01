-- Neutral sample for independent panels and the reference producer tests.
local function sample(seq,start)
  local rows={}
  for i=seq,seq+11 do
    rows[#rows+1]={id=string.format("%016d",i),label="Item "..i,
      ms=start+(i-seq-11)*500+(seq-1)*500,category="group"..i%3,
      bytes=i%5~=0 and (i%7)*20 or nil}
  end
  return {issuer="lab",dataset="samples",rows=rows}
end
return {sample=sample}
