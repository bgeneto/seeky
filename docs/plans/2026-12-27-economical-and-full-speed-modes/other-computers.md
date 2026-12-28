# The two speeds on other computers

One script for the three checks of step S5.2. All measurements of this plan
come from one computer: a hybrid processor with 8 performance and 16 efficient
cores, a dedicated card, no battery, Windows 11. The rules for other computers
have unit tests with made-up processors; nobody has seen them work.

| Check | Computer | What only it can show |
|---|---|---|
| A | A processor with one kind of core, such as most AMD ones | The default takes at most 4 threads and half of the cores, and names no core |
| B | A notebook with two kinds of cores, on battery | The efficient cores do the work, and full speed ends with the charger |
| C | Windows 10 | The requests for cores and quality of service work, or are ignored without an error |

## Before

1. Build the installer from a commit that contains this plan, on the usual
   computer, and copy `target\release\bundle\nsis\Seeky_<version>_x64-setup.exe`
   to the test computer:

   ```powershell
   cd apps\desktop; npm run tauri build
   ```

2. Use a folder of about 1,000 documents that may be read by a test. The same
   folder is indexed twice, so keep it on the local disk.
3. Install Seeky there. In **Settings > Performance**, choose **CPU**, so that
   the numbers of the computers can be compared.
4. Close other programs. On the notebook, charge the battery to at least 80 %.

## Steps

1. Open the Task Manager, **Performance > CPU**, right-click the graph, and
   choose **Change graph to > Logical processors**.
2. Add the folder in **Local Files** and note the time. Let it run at the
   default speed until the row says that the folder is indexed. Note:
   - the time,
   - which logical processors work, and about how busy the whole processor is,
   - **Settings > Diagnostics > Indexing on efficient cores** (check B; on a
     processor with one kind of core this row must be absent),
   - while it runs, search ten times: the results come without a wait that you
     notice.
3. Remove the folder, add it again, and choose **Full speed** at once. Note the
   same values. It must be faster than the default, and on a processor with two
   kinds of cores the performance cores must work.
4. Check B only:
   - pull the charger while full speed runs: the row goes back to the default
     speed within a few seconds, and says so;
   - on battery, index the folder once more at the default speed and note the
     percent of battery before and after;
   - choose **Full speed** on battery: it starts, and the note says that it runs
     on battery.
5. Open **Settings > Diagnostics > Open logs folder** and keep the lines of the
   two runs:

   ```powershell
   Select-String -Path "$env:LOCALAPPDATA\ai.seeky.desktop\logs\*" -Pattern "index.summary|index.cpu_sets|WARN|ERROR" | Set-Content "$HOME\Desktop\seeky-two-speeds.txt"
   ```

   They contain no file name and no text of a document.

## What must hold

- The index is complete after each run, with no failed file that the other run
  does not have.
- The default keeps about 4 logical processors busy, and fewer on a processor
  with less than 8 physical cores.
- B: `semantic_efficient_cores` is 80 or more. If it is lower at the start, one
  `index.cpu_sets` line follows, and the share rises after it.
- A: Diagnostics has no row **Indexing on efficient cores**, and the log no
  `index.cpu_sets` line.
- C: a request that Windows refuses is no error and leaves no line in the log,
  so look at the graph: the default must still work with few threads.
- Full speed is not slower than the default in any of them.

Write the numbers below, with the processor's number of cores and kinds, not the
name of the computer.

| Check | Cores | Default: time, processor use, efficient cores | Full speed: time, processor use | Result |
|---|---|---|---|---|
| A | | | | |
| B | | | | |
| C | | | | |
