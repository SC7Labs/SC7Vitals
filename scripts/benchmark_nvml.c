// Optional developer probe. No driver writes, no process or hardware values printed.
#define _POSIX_C_SOURCE 200809L
#include <nvml.h>
#include <stdio.h>
#include <time.h>

enum { samples = 10, fields = 14 };
static double us(clockid_t clock) {
    struct timespec t;
    clock_gettime(clock, &t);
    return 1e6 * t.tv_sec + t.tv_nsec / 1000.0;
}

int main(void) {
    nvmlDevice_t dev;
    if (nvmlInit_v2() != NVML_SUCCESS) return 1;
    if (nvmlDeviceGetHandleByIndex_v2(0, &dev) != NVML_SUCCESS) {
        nvmlShutdown();
        return 1;
    }
    double cpu[fields] = {0}, wall[fields] = {0};
    unsigned failures[fields] = {0};
    const char *labels[fields];
    for (int pass = 0; pass <= samples; ++pass) {
        double next = us(CLOCK_MONOTONIC) + 1e6;
        unsigned index = 0, u, count = 16;
        char name[128];
        nvmlProcessInfo_t processes[16];
        nvmlPciInfo_t pci;
        nvmlUtilization_t util;
        nvmlTemperature_t temp = {.version = nvmlTemperature_v1};
        nvmlFanSpeedInfo_t fan = {.version = nvmlFanSpeedInfo_v1};
        nvmlMemory_v2_t mem = {.version = nvmlMemory_v2};
#define PROBE(label, expression) do {                              \
        double start = us(CLOCK_MONOTONIC);                        \
        double thread = us(CLOCK_THREAD_CPUTIME_ID);               \
        nvmlReturn_t status = (expression);                        \
        if (pass > 0) {                                           \
            cpu[index] += us(CLOCK_THREAD_CPUTIME_ID) - thread;    \
            wall[index] += us(CLOCK_MONOTONIC) - start;            \
            failures[index] += (status != NVML_SUCCESS);           \
        }                                                         \
        labels[index++] = (label);                                \
    } while (0)
        PROBE("device", nvmlDeviceGetCount_v2(&u));
        PROBE("pci", nvmlDeviceGetPciInfo_v3(dev, &pci));
        PROBE("name", nvmlDeviceGetName(dev, name, sizeof name));
        PROBE("utilization", nvmlDeviceGetUtilizationRates(dev, &util));
        PROBE("temperature", nvmlDeviceGetTemperatureV(dev, &temp));
        PROBE("memory", nvmlDeviceGetMemoryInfo_v2(dev, &mem));
        PROBE("fan_rpm", nvmlDeviceGetFanSpeedRPM(dev, &fan));
        PROBE("core_clock", nvmlDeviceGetClockInfo(dev, NVML_CLOCK_GRAPHICS, &u));
        PROBE("mem_clock", nvmlDeviceGetClockInfo(dev, NVML_CLOCK_MEM, &u));
        PROBE("power", nvmlDeviceGetPowerUsage(dev, &u));
        PROBE("fan_percent", nvmlDeviceGetFanSpeed(dev, &u));
        PROBE("pcie_rx", nvmlDeviceGetPcieThroughput(dev, NVML_PCIE_UTIL_RX_BYTES, &u));
        PROBE("pcie_tx", nvmlDeviceGetPcieThroughput(dev, NVML_PCIE_UTIL_TX_BYTES, &u));
        PROBE("compute", nvmlDeviceGetComputeRunningProcesses_v3(dev, &count, processes));
#undef PROBE
        double left = next - us(CLOCK_MONOTONIC);
        if (pass < samples && left > 0) {
            struct timespec delay = {.tv_nsec = (long)(left * 1000.)};
            nanosleep(&delay, NULL);
        }
    }
    nvmlShutdown();
    for (int i = 0; i < fields; ++i) {
        printf("%-12s CPU_us=%7.1f wall_us=%7.1f failures=%u\n", labels[i],
               cpu[i] / samples, wall[i] / samples, failures[i]);
    }
    return 0;
}
