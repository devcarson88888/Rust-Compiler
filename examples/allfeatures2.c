#include <stdio.h>

int fact(int n) {
    if (n <= 1) return 1;
    return n * fact(n - 1);
}

int main(void) {
    int a;
    int b;
    int i;
    int v;
    int m[2][2];
    int *p;
    double d;

    b = 2;
    a = (1, 2, 3) + b;              /* 逗号表达式: a = 5 */
    printf("comma=%d\n", a);
    printf("fact5=%d\n", fact(5));   /* 递归: 120 */

    b = 0;
    i = 0;
loop:
    if (i >= 3) goto done;
    b = b + i;
    i = i + 1;
    goto loop;
done:
    printf("loop=%d\n", b);         /* goto 后向循环: 3 */

    v = 7;
    p = &v;
    *p = *p + 5;
    printf("ptr=%d\n", *p);         /* 指针: 12 */

    m[0][0] = 1;
    m[0][1] = 2;
    m[1][1] = 9;
    i = 1;
    printf("array=%d\n", m[i][i]);  /* 多维数组: 9 */

    d = 1.5;
    printf("float=%f\n", d + 2.25); /* 浮点: 3.750000 */

    return a + b + *p + m[i][i] + fact(5); /* 5 + 3 + 12 + 9 + 120 = 149 */
}
