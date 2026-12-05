package main

import (
	"bufio"
	"fmt"
	"os"
)

func inbounds(x, y, n, m int) bool {
	return x >= 0 && x < n && y >= 0 && y < m
}

func findsquares(x0, y0, n, m int, input [][]bool) int {
	squares := 0
	for x1, row := range input {
		if x1 <= x0 {
			continue
		}
		for y1, ok := range row {
			if !ok || y1 < y0 || (x0 == x1 && y0 == y1) {
				continue
			}

			dx, dy := x1-x0, y1-y0
			x2, y2 := x0-dy, y0+dx
			x3, y3 := x1-dy, y1+dx
			if inbounds(x2, y2, n, m) && inbounds(x3, y3, n, m) &&
				input[x2][y2] && input[x3][y3] {
				squares += 1
			}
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
				squares += findsquares(i, j, N, M, input)
			}
		}
	}

	fmt.Println(squares)
}
