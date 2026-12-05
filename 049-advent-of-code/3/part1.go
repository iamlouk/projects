package main

import (
	"bufio"
	"fmt"
	"os"
)

func issquare(x0, y0, N, M int, input [][]bool) int {
	squares := 0
	for d := 1; x0+d < N && y0+d < M; d++ {
		x1, y1 := x0+d, y0+d
		if input[x1][y1] && input[x0][y1] && input[x1][y0] {
			squares += 1
		}
	}

	return squares
}

func main() {
	s := bufio.NewScanner(os.Stdin)
	input := [][]bool{}
	for s.Scan() {
		row := []bool{}
		for _, r := range s.Text() {
			row = append(row, r == '#')
			if r == '#' {
				fmt.Printf("T")
			} else {
				fmt.Printf("_")
			}
		}
		input = append(input, row)
		fmt.Println()
	}
	if err := s.Err(); err != nil {
		panic(err)
	}

	squares := 0
	N := len(input)
	M := len(input[0])
	for i, row := range input {
		for j, t := range row {
			if t {
				squares += issquare(i, j, N, M, input)
			}
		}
	}

	fmt.Println(squares)
}
