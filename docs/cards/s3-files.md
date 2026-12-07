# Amazon S3 Files

S3 Files gives you an NFS file system that is linked to an S3 bucket or prefix. Applications read and write files as usual, and the data is synchronised both ways with the bucket.

## Key ideas

- **File system**: the NFS file system, linked to one bucket or prefix.
- **Mount target**: a network endpoint in a subnet, so clients in that availability zone can mount the file system.
- **Access point**: an entry point that can force a user identity and a root directory for clients that use it.
- **Sync**: the link that moves changes between the file system and the bucket.

## In neboto

- One list of file systems, up to 200. The list call returns little, so the Overview and Tags sections fetch the rest when you open them.
- Sections are Overview, Mount Targets, Access Points, Sync, Policy and Tags. All are fetched on first view.
- The linked bucket shows as its ARN and Enter jumps to it. The bucket pane in @s3 has a File Systems section that links back here.
- Access points stop at 100, with a note when there are more.
- A missing file system policy reads as "No file system policy attached", not as an error.
- Because the list rows carry no tags, a tag: search does not see S3 Files tags.

## Learn more

- Working with S3 Files: https://docs.aws.amazon.com/AmazonS3/latest/userguide/s3-files.html
- Amazon S3 documentation: https://docs.aws.amazon.com/AmazonS3/latest/userguide/Welcome.html
