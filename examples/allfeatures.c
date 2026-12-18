/* features.c — 覆盖 RCL 新增 C 语法：运算符 / 控制流 / 数组 / switch */
int main(void)
{
    int a[4];
    int i;
    int sum;
    int x;

    a[0] = 3;
    a[1] = 6;
    a[2] = 9;
    a[3] = 12;

    sum = 0;
    for (i = 0; i < 4; i++) {
        if (a[i] % 2 == 0 && a[i] > 0) {
            sum += a[i];       /* 偶数累加: 6 + 12 = 18 */
        } else {
            continue;
        }
    }

    x = sum >> 1;              /* 18 >> 1 = 9  */
    x = x < 20 ? x + 5 : x - 5; /* 9 < 20 -> 14 */

    switch (x) {
        case 20: return sum & 15;
        case 30: return sum | 1;
        default: return ~sum + 100; /* ~18 + 100 = 81 */
    }
    return 0;
}
