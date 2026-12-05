#!/bin/bash

program=$(cat /dev/stdin)

numr=0
numo=0
numy=0
numg=0
numb=0
numv=0
for ((i = 0; i < ${#program}; i++)); do
  next="${program:i:1}"
  case "$next" in
  "r")
    ((numr++))
    ;;
  "o")
    ((numo++))
    ;;
  "y")
    ((numy++))
    ;;
  "g")
    ((numg++))
    ;;
  "b")
    ((numb++))
    ;;
  "v")
    ((numv++))
    ;;
  *)
    echo "WTF? -> $next"
    exit 1
    ;;
  esac
done

rearanged=""
rearanged+=$(printf '%*s' $numr '' | tr ' ' "r")
rearanged+=$(printf '%*s' $numv '' | tr ' ' "v")
rearanged+=$(printf '%*s' $numb '' | tr ' ' "b")
rearanged+=$(printf '%*s' $numg '' | tr ' ' "g")
rearanged+=$(printf '%*s' $numy '' | tr ' ' "y")
rearanged+=$(printf '%*s' $numo '' | tr ' ' "o")

echo $program
echo $rearanged
exec ./part1.bash <<<"$rearanged"
exit 0
