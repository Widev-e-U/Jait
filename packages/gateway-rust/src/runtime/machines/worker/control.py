def control(root, request):
    # The gateway supplies only a live, owner-scoped job ID. No process ID,
    # path or command is accepted. A late signal cannot create a new job.
    job = request["job"]
    path = job_path(root, job)
    if read_regular(path / ".machine-job", 64) != job.encode():
        raise ValueError("unmarked job")
    name = {"renew": ".pulse", "stop": ".cancel"}[request["signal"]]
    try:
        # Never open an existing marker for writing, even if it is a link.
        with (path / name).open("xb"):
            pass
    except FileExistsError:
        if read_regular(path / name, 1):
            raise ValueError("invalid marker")
    return {"signalled": True}


main(control)
