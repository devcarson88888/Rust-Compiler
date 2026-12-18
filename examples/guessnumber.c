#include <stdio.h>

/* Guess the number - RCL C subset version of the Rust example. */
int main(void) {
    puts("Guess the number!");
    puts("Please input your guess.");
    int guess;
    scanf("%d", &guess);
    printf("You guessed: %d\n", guess);
    return 0;
}
