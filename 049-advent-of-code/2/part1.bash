#!/bin/bash

program=$(cat /dev/stdin)

pos=0
total=0
waypoints="roygbvroygbvroygbvroygbvroygbvroygbvroygbvroygbv"
for ((i = 0; i < ${#program}; i++)); do
  next="${program:i:1}"

  for ((j = 0; j < 6; j++)); do
    ((pos++))
    ((total++))
    waypoint="${waypoints:pos:1}"

    if [[ "$waypoint" == "$next" ]]; then
      break
    fi
  done

  ((pos %= 6))
done

echo $total
