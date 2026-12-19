/* RCL 时间库声明整数子集（msvcrt.dll，IAT 导入）。
 * time() 返回 64 位时间戳，rcl 用 int 变量槽（8 字节）接收。
 */
int time(int timer);
int clock(void);
int difftime(int time1, int time0);
